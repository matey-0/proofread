//! Stage C: word-level diff, hunk grouping and accept/reject state handling.
//!
//! Offsets stored in [`Correction`] are UTF-16 code unit offsets into the
//! original text, matching CodeMirror and the rest of the Rust/JS boundary.
//! The diff is typography-insensitive: curly and straight quotes/apostrophes
//! and the common dashes compare equal, and pure CRLF/LF line-ending
//! differences are ignored. Equal tokens keep the original glyphs when the
//! output is rebuilt.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use serde::{Deserialize, Serialize};
use similar::{Algorithm, DiffOp, capture_diff_slices};
use ts_rs::TS;

use crate::analysis::stats::sentence_spans;
use crate::lint::{
    Category, Diagnostic, DiagnosticSource, Severity as DiagnosticSeverity,
};
use crate::offsets::{byte_to_utf16, utf16_to_byte};
use crate::settings::ProtectedSpansConfig;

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

/// An alternative replacement proposed by a linter and preferred by the
/// optional Stage 8 disagreement adjudicator. Surfaced as a one-click option
/// on the card rather than silently overwriting the proofreading model's
/// choice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct CorrectionAlternative {
    /// Replacement text for the owning correction's exact original span.
    pub replacement: String,
    /// Human-readable source label (e.g. "Harper", "Vale", or "Model").
    pub source: String,
    /// Optional short note explaining why the alternative was suggested.
    #[serde(default)]
    pub reason: Option<String>,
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
    /// True when the optional decision check judged the change unnecessary or
    /// meaning-altering: the UI starts the card rejected and tags it "optional".
    #[serde(default)]
    pub optional: bool,
    /// True when the edit touches a protected span (direct quotation,
    /// number/date/unit, URL, email, code, or proper noun/diacritic): starts
    /// rejected and tagged "protected".
    #[serde(default)]
    pub protected: bool,
    /// Short human-readable reason why the edit was flagged protected.
    #[serde(default)]
    pub protected_reason: Option<String>,
    /// True when a deterministic sanity guard (introduced repeated word or
    /// dropped paragraph break) or a substantive Stage E verification finding
    /// rejected the edit by default.
    #[serde(default)]
    pub guard_rejected: bool,
    /// Warnings from deterministic sanity guards and Stage E linter
    /// verification (new diagnostics found on the corrected text).
    #[serde(default)]
    pub warnings: Vec<String>,
    /// Optional alternative replacement surfaced by Stage 8 disagreement
    /// adjudication (one-click switch on the card; never silently overwrites
    /// the model's edit).
    #[serde(default)]
    pub alternative: Option<CorrectionAlternative>,
}

/// A contiguous aligned sentence group in the original text (1..N original
/// sentences mapped to 1..M revised sentences) owning one or more ordered
/// correction hunks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct SentenceGroup {
    pub id: String,
    pub orig_start: usize,
    pub orig_end: usize,
    pub orig: String,
    pub correction_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct DiffResult {
    pub corrections: Vec<Correction>,
    #[serde(default)]
    pub groups: Vec<SentenceGroup>,
    pub added_words: usize,
    pub removed_words: usize,
}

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

fn spans_overlap(a_start: usize, a_end: usize, b_start: usize, b_end: usize) -> bool {
    if a_start == a_end {
        b_start <= a_start && a_start < b_end
    } else if b_start == b_end {
        a_start <= b_start && b_start < a_end
    } else {
        a_start < b_end && b_start < a_end
    }
}

/// Harper beats LanguageTool and Vale when two fixes overlap on a hunk.
fn correction_priority(source: DiagnosticSource) -> u8 {
    match source {
        DiagnosticSource::Harper => 0,
        DiagnosticSource::LanguageTool => 1,
        DiagnosticSource::Vale => 2,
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
/// errors.
fn base_severity_for(category: Category) -> CorrectionSeverity {
    match category {
        Category::Spelling | Category::Grammar => CorrectionSeverity::Medium,
        Category::Punctuation | Category::Capitalisation | Category::Style => {
            CorrectionSeverity::Low
        }
    }
}

fn severity_for(category: Category, flagged_high: bool) -> CorrectionSeverity {
    if flagged_high {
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

/// Compute corrections between `original` and `corrected` using the default
/// protected-span guards (all categories enabled).
///
/// Offsets are UTF-16 code unit offsets in `original`.
pub fn diff_corrections(
    original: &str,
    corrected: &str,
    diagnostics: &[Diagnostic],
) -> DiffResult {
    diff_corrections_with_protected(
        original,
        corrected,
        diagnostics,
        ProtectedSpansConfig::default(),
    )
}

/// Compute corrections between `original` and `corrected`, applying only the
/// protected-span categories enabled in `protected_spans`.
pub fn diff_corrections_with_protected(
    original: &str,
    corrected: &str,
    diagnostics: &[Diagnostic],
    protected_spans: ProtectedSpansConfig,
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
        let severity = severity_for(category, flagged_high);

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
            optional: false,
            protected: false,
            protected_reason: None,
            guard_rejected: false,
            warnings: Vec::new(),
            alternative: None,
        });
    }

    apply_protected_span_guards_with_config(original, &mut corrections, protected_spans);
    apply_sanity_guards(original, &mut corrections);
    apply_substantive_deletion_warnings(original, &mut corrections);

    let groups = group_corrections_by_sentence(original, &corrections);
    DiffResult {
        corrections,
        groups,
        added_words,
        removed_words,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProtectedKind {
    Code,
    UrlOrEmail,
    DirectQuote,
    NumberDateUnit,
    ProperNounOrDiacritic,
}

impl ProtectedKind {
    fn reason(self) -> &'static str {
        match self {
            Self::Code => "Inside code",
            Self::UrlOrEmail => "Touches a URL or email address",
            Self::DirectQuote => "Inside a direct quotation",
            Self::NumberDateUnit => "Touches a number, date or unit",
            Self::ProperNounOrDiacritic => "Touches a proper noun or diacritic",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProtectedSpan {
    start: usize,
    end: usize,
    kind: ProtectedKind,
    /// For direct quotations, the closing quote boundary in `original` so we
    /// can distinguish UK outer quote punctuation from edits to the quoted text.
    quote_close_end: Option<usize>,
}

/// True when a hunk overlaps the interior of `[span_start, span_end)`.
/// Zero-length insertions right at the left or right boundary sit outside
/// the span and do not trigger the guard (for example inserting a comma before
/// an opening quote).
fn overlaps_protected_interior(
    hunk_start: usize,
    hunk_end: usize,
    span_start: usize,
    span_end: usize,
) -> bool {
    if span_start >= span_end {
        return false;
    }
    if hunk_start == hunk_end {
        span_start < hunk_start && hunk_start < span_end
    } else {
        hunk_start < span_end && span_start < hunk_end
    }
}

/// Detect fenced (` ``` `) and inline (`` `...` ``) code spans as byte ranges.
fn find_code_spans(text: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        // Fenced code block at start of line (after optional spaces/tabs).
        let at_line_start = i == 0 || bytes[i - 1] == b'\n';
        if at_line_start {
            let mut j = i;
            while j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
                j += 1;
            }
            if text[j..].starts_with("```") {
                let mut fence_len = 3usize;
                while j + fence_len < bytes.len() && bytes[j + fence_len] == b'`' {
                    fence_len += 1;
                }
                let fence = &text[j..j + fence_len];
                // Advance past the opening fence line.
                let mut cursor = text[j + fence_len..]
                    .find('\n')
                    .map_or(bytes.len(), |off| j + fence_len + off + 1);
                let mut end = bytes.len();
                while cursor < bytes.len() {
                    let line_end = text[cursor..]
                        .find('\n')
                        .map_or(bytes.len(), |off| cursor + off);
                    let trimmed = text[cursor..line_end].trim();
                    if trimmed.starts_with(fence) && trimmed.chars().all(|ch| ch == '`') {
                        end = if line_end < bytes.len() {
                            line_end + 1
                        } else {
                            line_end
                        };
                        break;
                    }
                    cursor = if line_end < bytes.len() {
                        line_end + 1
                    } else {
                        bytes.len()
                    };
                }
                spans.push(j..end);
                i = end;
                continue;
            }
        }

        if bytes[i] == b'`' {
            let start = i;
            let mut ticks = 0usize;
            while i + ticks < bytes.len() && bytes[i + ticks] == b'`' {
                ticks += 1;
            }
            let open_end = start + ticks;
            // Inline code spans stay within the same paragraph.
            let limit = text[open_end..]
                .find("\n\n")
                .map_or(bytes.len(), |off| open_end + off);
            let mut scan = open_end;
            let mut found = None;
            while scan < limit {
                if bytes[scan] == b'`' {
                    let mut close_ticks = 0usize;
                    while scan + close_ticks < limit && bytes[scan + close_ticks] == b'`' {
                        close_ticks += 1;
                    }
                    if close_ticks == ticks {
                        found = Some(scan + close_ticks);
                        break;
                    }
                    scan += close_ticks;
                } else {
                    scan += 1;
                }
            }
            if let Some(end) = found {
                spans.push(start..end);
                i = end;
                continue;
            }
            i = open_end;
            continue;
        }

        i += 1;
    }

    spans
}

fn inside_any(start: usize, end: usize, ranges: &[Range<usize>]) -> bool {
    ranges
        .iter()
        .any(|range| start < range.end && range.start < end)
}

fn is_url_token(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    if let Some(rest) = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .or_else(|| lower.strip_prefix("mailto:"))
    {
        return !rest.is_empty();
    }
    if let Some(rest) = lower.strip_prefix("www.") {
        return rest.contains('.') && rest.len() >= 4;
    }
    false
}

fn is_email_token(token: &str) -> bool {
    let Some((local, domain)) = token.split_once('@') else {
        return false;
    };
    if local.is_empty() || domain.is_empty() || domain.contains('@') {
        return false;
    }
    if !local
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '%' | '+' | '-'))
    {
        return false;
    }
    let Some((_, tld)) = domain.rsplit_once('.') else {
        return false;
    };
    tld.len() >= 2
        && tld.chars().all(|ch| ch.is_ascii_alphabetic())
        && domain
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-'))
}

fn find_url_and_email_spans(text: &str, code_spans: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let mut offset = 0usize;
    for raw in text.split_whitespace() {
        let Some(rel) = text[offset..].find(raw) else {
            break;
        };
        let mut start = offset + rel;
        let mut end = start + raw.len();
        offset = end;

        while start < end {
            let Some(ch) = text[start..end].chars().next() else {
                break;
            };
            if matches!(ch, '(' | '[' | '{' | '<' | '"' | '\'' | '“' | '‘') {
                start += ch.len_utf8();
            } else {
                break;
            }
        }
        while end > start {
            let Some(ch) = text[start..end].chars().next_back() else {
                break;
            };
            if matches!(
                ch,
                '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '>' | '"' | '\'' | '”' | '’'
            ) {
                end -= ch.len_utf8();
            } else {
                break;
            }
        }
        if start >= end || inside_any(start, end, code_spans) {
            continue;
        }
        let candidate = &text[start..end];
        if is_url_token(candidate) || is_email_token(candidate) {
            spans.push(start..end);
        }
    }
    spans
}

fn is_speech_verb(word: &str) -> bool {
    matches!(
        word,
        "said"
            | "says"
            | "say"
            | "asked"
            | "asks"
            | "ask"
            | "replied"
            | "replies"
            | "reply"
            | "answered"
            | "answers"
            | "answer"
            | "countered"
            | "counters"
            | "wrote"
            | "writes"
            | "write"
            | "whispered"
            | "shouted"
            | "cried"
            | "muttered"
            | "yelled"
            | "screamed"
            | "added"
            | "noted"
            | "continued"
            | "called"
            | "read"
            | "reads"
            | "quoted"
            | "stated"
            | "declared"
            | "exclaimed"
            | "recalled"
            | "remarked"
            | "observed"
            | "thought"
            | "thinks"
    )
}

fn is_elision_after_single_quote(after: &str) -> bool {
    let lower: String = after
        .chars()
        .take_while(|ch| ch.is_alphabetic())
        .flat_map(char::to_lowercase)
        .collect();
    matches!(
        lower.as_str(),
        "tis" | "twas" | "twere" | "em" | "cause" | "til" | "bout" | "round" | "n"
    )
}

fn paragraph_byte_ranges(text: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = 0usize;
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            let mut j = i + 1;
            let mut newlines = 1usize;
            while j < bytes.len() {
                match bytes[j] {
                    b'\n' => {
                        newlines += 1;
                        j += 1;
                    }
                    b'\r' | b' ' | b'\t' => j += 1,
                    _ => break,
                }
            }
            if newlines >= 2 {
                if start < i {
                    ranges.push(start..i);
                }
                start = j;
                i = j;
                continue;
            }
        }
        i += 1;
    }
    if start < bytes.len() {
        ranges.push(start..bytes.len());
    }
    ranges
}

fn is_attributed_before(paragraph: &str, open_rel: usize) -> bool {
    let before = paragraph[..open_rel].trim_end();
    if before.is_empty() {
        // Standalone dialogue line starting a paragraph (e.g. “Come in.”).
        return true;
    }
    if before.ends_with(':') {
        return true;
    }
    let trimmed = before.trim_end_matches(|ch: char| matches!(ch, ',' | ';' | '—' | '–' | '-'));
    let last_word: String = trimmed
        .rsplit(|ch: char| !is_word_char(ch))
        .next()
        .unwrap_or_default()
        .to_lowercase();
    is_speech_verb(&last_word)
}

fn is_attributed_after(paragraph: &str, close_end_rel: usize) -> bool {
    let after = paragraph[close_end_rel..].trim_start();
    if after.is_empty() {
        return false;
    }
    // Check up to the first 5 words before the next sentence terminator.
    let mut words_seen = 0usize;
    for token in tokenize(after) {
        if token.kind == TokenKind::Punctuation
            && token
                .text
                .chars()
                .any(|ch| matches!(ch, '.' | '!' | '?' | ';' | ':'))
        {
            break;
        }
        if token.kind == TokenKind::Word {
            words_seen += 1;
            if is_speech_verb(&token.text.to_lowercase()) {
                return true;
            }
            if words_seen >= 5 {
                break;
            }
        }
    }
    false
}

/// Find direct quotation interior spans, excluding contractions, elisions,
/// year abbreviations (`‘86`) and short unattributed scare quotes (`‘satire’`,
/// `“dictatorship”`).
fn find_direct_quote_spans(text: &str, code_spans: &[Range<usize>]) -> Vec<ProtectedSpan> {
    let mut spans = Vec::new();
    for para_range in paragraph_byte_ranges(text) {
        let para = &text[para_range.clone()];
        let chars: Vec<(usize, char)> = para.char_indices().collect();

        // Collect paired quotes of a given style (curly double, straight double,
        // curly single, straight single) within this paragraph.
        let mut pairs: Vec<(usize, usize, usize, usize)> = Vec::new();

        // 1) Curly double quotes “...”
        let mut open: Option<(usize, usize)> = None;
        for &(rel, ch) in &chars {
            let abs = para_range.start + rel;
            if inside_any(abs, abs + ch.len_utf8(), code_spans) {
                continue;
            }
            if ch == '“' && open.is_none() {
                open = Some((rel, rel + ch.len_utf8()));
            } else if ch == '”'
                && let Some((o_start, o_end)) = open.take()
            {
                pairs.push((o_start, o_end, rel, rel + ch.len_utf8()));
            }
        }

        // 2) Straight double quotes "..."
        let mut open_straight: Option<(usize, usize)> = None;
        for &(rel, ch) in &chars {
            let abs = para_range.start + rel;
            if inside_any(abs, abs + ch.len_utf8(), code_spans) {
                continue;
            }
            if ch == '"' {
                if let Some((o_start, o_end)) = open_straight.take() {
                    pairs.push((o_start, o_end, rel, rel + 1));
                } else {
                    open_straight = Some((rel, rel + 1));
                }
            }
        }

        // 3) Curly single quotes ‘...’ and straight single quotes '...'
        //    Carefully skip contractions (don’t), plural possessives (days’),
        //    year abbreviations (‘86) and elisions (’tis).
        let mut open_single: Option<(usize, usize, char)> = None;
        for (idx, &(rel, ch)) in chars.iter().enumerate() {
            let abs = para_range.start + rel;
            if inside_any(abs, abs + ch.len_utf8(), code_spans) {
                continue;
            }
            let prev = idx.checked_sub(1).map(|i| chars[i].1);
            let next = chars.get(idx + 1).map(|&(_, c)| c);
            let between_words =
                prev.is_some_and(is_word_char) && next.is_some_and(is_word_char);
            if between_words {
                continue;
            }
            let after_str = &para[rel + ch.len_utf8()..];
            match open_single {
                None => {
                    let is_opener = matches!(ch, '‘' | '\'')
                        && prev.is_none_or(|p| {
                            p.is_whitespace()
                                || matches!(p, '(' | '[' | '{' | '—' | '–' | '-' | '“' | '"')
                        })
                        && next.is_some_and(|n| !n.is_ascii_digit() && !n.is_whitespace())
                        && !is_elision_after_single_quote(after_str);
                    if is_opener {
                        open_single = Some((rel, rel + ch.len_utf8(), ch));
                    }
                }
                Some((o_start, o_end, opener_ch)) => {
                    let matching_closer =
                        (opener_ch == '‘' && ch == '’') || (opener_ch == '\'' && ch == '\'');
                    if !matching_closer {
                        continue;
                    }
                    // Skip plural possessives like `days’ time` if another
                    // matching closer appears later in this paragraph.
                    let looks_plural_possessive = prev.is_some_and(|p| matches!(p, 's' | 'S'))
                        && next.is_some_and(char::is_whitespace)
                        && chars[idx + 1..].iter().any(|&(_, c)| c == ch);
                    if looks_plural_possessive {
                        continue;
                    }
                    pairs.push((o_start, o_end, rel, rel + ch.len_utf8()));
                    open_single = None;
                }
            }
        }

        for (open_start, open_end, close_start, close_end) in pairs {
            let interior = &para[open_end..close_start];
            let words = count_words(interior);
            if words == 0 {
                continue;
            }
            let is_direct = words >= 4
                || is_attributed_before(para, open_start)
                || is_attributed_after(para, close_end);
            if is_direct {
                spans.push(ProtectedSpan {
                    start: para_range.start + open_end,
                    end: para_range.start + close_start,
                    kind: ProtectedKind::DirectQuote,
                    quote_close_end: Some(para_range.start + close_end),
                });
            }
        }
    }
    spans
}

fn is_unit_word(word: &str) -> bool {
    matches!(
        word,
        "ms" | "s"
            | "sec"
            | "secs"
            | "min"
            | "mins"
            | "hr"
            | "hrs"
            | "km"
            | "m"
            | "cm"
            | "mm"
            | "mi"
            | "ft"
            | "yd"
            | "kg"
            | "g"
            | "mg"
            | "lb"
            | "lbs"
            | "oz"
            | "ml"
            | "l"
            | "kb"
            | "mb"
            | "gb"
            | "tb"
            | "hz"
            | "khz"
            | "mhz"
            | "ghz"
            | "px"
            | "pt"
            | "em"
            | "rem"
            | "kw"
            | "mw"
            | "mph"
            | "wpm"
            | "guineas"
            | "guinea"
            | "pounds"
            | "dollars"
            | "euros"
            | "pence"
            | "cents"
    )
}

fn is_month_or_day(word: &str) -> bool {
    matches!(
        word,
        "january"
            | "february"
            | "march"
            | "april"
            | "may"
            | "june"
            | "july"
            | "august"
            | "september"
            | "october"
            | "november"
            | "december"
            | "monday"
            | "tuesday"
            | "wednesday"
            | "thursday"
            | "friday"
            | "saturday"
            | "sunday"
    )
}

fn find_number_date_unit_spans(text: &str, code_spans: &[Range<usize>]) -> Vec<Range<usize>> {
    let tokens = tokenize(text);
    let mut spans: Vec<Range<usize>> = Vec::new();
    let mut i = 0usize;

    while i < tokens.len() {
        let token = &tokens[i];
        if inside_any(token.start, token.end, code_spans) {
            i += 1;
            continue;
        }
        let has_digit = token.kind == TokenKind::Word && token.text.chars().any(|c| c.is_ascii_digit());
        if has_digit {
            let mut start = token.start;
            let mut end = token.end;
            // Include leading currency/sign/year apostrophe (£50, $100, ‘86).
            if i > 0 && tokens[i - 1].kind == TokenKind::Punctuation {
                let prev = tokens[i - 1].text;
                if prev.ends_with(['£', '$', '€', '¥', '‘', '\'']) {
                    start = tokens[i - 1].end - prev.chars().next_back().unwrap().len_utf8();
                }
            }
            // Include decimal/thousands/date/time continuations (3.14, 1,000, 21/05/2025, 12:30).
            while i + 2 < tokens.len()
                && tokens[i + 1].kind == TokenKind::Punctuation
                && matches!(tokens[i + 1].text, "." | "," | "/" | ":")
                && tokens[i + 2].kind == TokenKind::Word
                && tokens[i + 2].text.chars().any(|c| c.is_ascii_digit())
            {
                end = tokens[i + 2].end;
                i += 2;
            }
            // Include immediately attached % or ° / °C / °F.
            if i + 1 < tokens.len()
                && tokens[i + 1].kind == TokenKind::Punctuation
                && tokens[i + 1].text.starts_with(['%', '°'])
            {
                let first = tokens[i + 1].text.chars().next().unwrap();
                end = tokens[i + 1].start + first.len_utf8();
                if first == '°'
                    && i + 2 < tokens.len()
                    && tokens[i + 2].kind == TokenKind::Word
                    && matches!(tokens[i + 2].text, "C" | "F")
                {
                    end = tokens[i + 2].end;
                    i += 2;
                }
            }
            // Include an immediately following unit word (e.g. "10 kg", "1000 guineas").
            if i + 2 < tokens.len()
                && tokens[i + 1].kind == TokenKind::Whitespace
                && !tokens[i + 1].text.contains('\n')
                && tokens[i + 2].kind == TokenKind::Word
                && is_unit_word(&tokens[i + 2].text.to_ascii_lowercase())
            {
                end = tokens[i + 2].end;
                i += 2;
            }
            spans.push(start..end);
        } else if token.kind == TokenKind::Word
            && token.text.chars().next().is_some_and(char::is_uppercase)
            && is_month_or_day(&token.text.to_ascii_lowercase())
        {
            spans.push(token.start..token.end);
        }
        i += 1;
    }

    spans
}

fn is_pronoun_i(word: &str) -> bool {
    let normalized: String = word
        .chars()
        .map(normalize_char)
        .flat_map(char::to_lowercase)
        .collect();
    matches!(
        normalized.as_str(),
        "i" | "i'm" | "i've" | "i'd" | "i'll"
    )
}

fn has_diacritic(word: &str) -> bool {
    word.chars()
        .any(|ch| !ch.is_ascii() && (ch.is_alphabetic() || is_combining_mark(ch)))
}

fn is_acronym(word: &str) -> bool {
    let mut upper = 0usize;
    for ch in word.chars() {
        if ch.is_alphabetic() {
            if ch.is_uppercase() {
                upper += 1;
            } else {
                return false;
            }
        }
    }
    upper >= 2
}

fn strip_possessive(word: &str) -> &str {
    for suffix in ["'s", "’s", "'S", "’S", "'", "’"] {
        if let Some(stem) = word.strip_suffix(suffix)
            && !stem.is_empty()
        {
            return stem;
        }
    }
    word
}

fn find_proper_noun_and_diacritic_spans(
    text: &str,
    code_spans: &[Range<usize>],
) -> Vec<Range<usize>> {
    let tokens = tokenize(text);
    let sentences = sentence_spans(text);

    // Byte start of the first word token in each sentence.
    let mut sentence_first_words: HashSet<usize> = HashSet::new();
    for sent in &sentences {
        if let Some(first_word) = tokens
            .iter()
            .find(|t| t.kind == TokenKind::Word && t.start >= sent.start && t.end <= sent.end)
        {
            sentence_first_words.insert(first_word.start);
        }
    }

    // Words that appear capitalised away from a sentence start anywhere in the
    // document are recognised as proper nouns even when they start a sentence.
    let mut mid_sentence_proper: HashSet<String> = HashSet::new();
    for token in &tokens {
        if token.kind != TokenKind::Word || inside_any(token.start, token.end, code_spans) {
            continue;
        }
        if sentence_first_words.contains(&token.start) {
            continue;
        }
        if token.text.chars().next().is_some_and(char::is_uppercase) && !is_pronoun_i(token.text) {
            mid_sentence_proper.insert(strip_possessive(token.text).to_lowercase());
        }
    }

    let mut spans = Vec::new();
    for token in &tokens {
        if token.kind != TokenKind::Word || inside_any(token.start, token.end, code_spans) {
            continue;
        }
        if has_diacritic(token.text) || is_acronym(token.text) {
            spans.push(token.start..token.end);
            continue;
        }
        if token.text.chars().next().is_some_and(char::is_uppercase) && !is_pronoun_i(token.text) {
            let is_initial = sentence_first_words.contains(&token.start);
            let stem_lower = strip_possessive(token.text).to_lowercase();
            if !is_initial || mid_sentence_proper.contains(&stem_lower) {
                spans.push(token.start..token.end);
            }
        }
    }

    spans
}

fn find_protected_spans_with_config(
    original: &str,
    config: ProtectedSpansConfig,
) -> Vec<ProtectedSpan> {
    if !config.code
        && !config.urls_and_emails
        && !config.quotes
        && !config.numbers
        && !config.proper_nouns
    {
        return Vec::new();
    }
    let code_spans = find_code_spans(original);

    let mut out = Vec::new();
    if config.code {
        for range in &code_spans {
            out.push(ProtectedSpan {
                start: range.start,
                end: range.end,
                kind: ProtectedKind::Code,
                quote_close_end: None,
            });
        }
    }
    if config.urls_and_emails {
        for range in find_url_and_email_spans(original, &code_spans) {
            out.push(ProtectedSpan {
                start: range.start,
                end: range.end,
                kind: ProtectedKind::UrlOrEmail,
                quote_close_end: None,
            });
        }
    }
    if config.quotes {
        out.extend(find_direct_quote_spans(original, &code_spans));
    }
    if config.numbers {
        for range in find_number_date_unit_spans(original, &code_spans) {
            out.push(ProtectedSpan {
                start: range.start,
                end: range.end,
                kind: ProtectedKind::NumberDateUnit,
                quote_close_end: None,
            });
        }
    }
    if config.proper_nouns {
        for range in find_proper_noun_and_diacritic_spans(original, &code_spans) {
            out.push(ProtectedSpan {
                start: range.start,
                end: range.end,
                kind: ProtectedKind::ProperNounOrDiacritic,
                quote_close_end: None,
            });
        }
    }
    out
}

/// True when a hunk only adjusts UK outer quote punctuation at the closing
/// quotation mark (for example `.”` -> `”.` or `,”` -> `”,`), without
/// changing any word inside the quotation.
fn is_outer_quote_punctuation_only(
    correction: &Correction,
    hunk_end: usize,
    span: &ProtectedSpan,
) -> bool {
    let Some(close_end) = span.quote_close_end else {
        return false;
    };
    if hunk_end < span.end || hunk_end > close_end + 4 {
        return false;
    }
    let touches_quote_glyph = correction
        .orig
        .chars()
        .chain(correction.replacement.chars())
        .any(|ch| matches!(ch, '”' | '"' | '’' | '\''));
    touches_quote_glyph
        && differs_only_in_case_punctuation_whitespace_or_typography(
            &correction.orig,
            &correction.replacement,
        )
}

/// True when a hunk on a proper noun only adds or removes a possessive suffix
/// (`'s` / `’s`) while keeping the exact proper-noun stem and casing intact.
fn is_possessive_only_on_proper_noun(correction: &Correction) -> bool {
    let old_words: Vec<&str> = tokenize(&correction.orig)
        .into_iter()
        .filter(|t| t.kind == TokenKind::Word)
        .map(|t| t.text)
        .collect();
    let new_words: Vec<&str> = tokenize(&correction.replacement)
        .into_iter()
        .filter(|t| t.kind == TokenKind::Word)
        .map(|t| t.text)
        .collect();
    if old_words.len() != 1 || new_words.len() != 1 {
        return false;
    }
    old_words[0] != new_words[0] && strip_possessive(old_words[0]) == strip_possessive(new_words[0])
}

/// True when a UTF-16 span in `original` overlaps the interior of any
/// protected span (code, URL/email, direct quotation, number/date/unit, or
/// proper noun/diacritic). Used by Stage 8 disagreement adjudication so
/// missed-error suggestions never propose editing protected text.
pub fn span_is_protected(original: &str, orig_start: usize, orig_end: usize) -> bool {
    span_is_protected_with_config(
        original,
        orig_start,
        orig_end,
        ProtectedSpansConfig::default(),
    )
}

/// Same as [`span_is_protected`], respecting per-category toggles in `config`.
pub fn span_is_protected_with_config(
    original: &str,
    orig_start: usize,
    orig_end: usize,
    config: ProtectedSpansConfig,
) -> bool {
    let spans = find_protected_spans_with_config(original, config);
    if spans.is_empty() {
        return false;
    }
    let start = utf16_to_byte(original, orig_start);
    let end = utf16_to_byte(original, orig_end);
    spans
        .iter()
        .any(|span| overlaps_protected_interior(start, end, span.start, span.end))
}

/// Stage 5 protected-span guard with all categories enabled.
pub fn apply_protected_span_guards(original: &str, corrections: &mut [Correction]) {
    apply_protected_span_guards_with_config(original, corrections, ProtectedSpansConfig::default());
}

/// Stage 5 protected-span guard: mark corrections that alter protected spans
/// enabled in `config` so they start rejected and tagged "protected".
pub fn apply_protected_span_guards_with_config(
    original: &str,
    corrections: &mut [Correction],
    config: ProtectedSpansConfig,
) {
    if corrections.is_empty() {
        return;
    }
    let spans = find_protected_spans_with_config(original, config);
    if spans.is_empty() {
        return;
    }

    for correction in corrections.iter_mut() {
        let hunk_start = utf16_to_byte(original, correction.orig_start);
        let hunk_end = utf16_to_byte(original, correction.orig_end);

        for span in &spans {
            if !overlaps_protected_interior(hunk_start, hunk_end, span.start, span.end) {
                continue;
            }
            if span.kind == ProtectedKind::DirectQuote
                && is_outer_quote_punctuation_only(correction, hunk_end, span)
            {
                continue;
            }
            if span.kind == ProtectedKind::ProperNounOrDiacritic
                && (is_possessive_only_on_proper_noun(correction)
                    || (!contains_word(&correction.orig) && !contains_word(&correction.replacement)))
            {
                continue;
            }
            if span.kind == ProtectedKind::NumberDateUnit
                && !contains_word(&correction.orig)
                && !contains_word(&correction.replacement)
            {
                // Pure punctuation adjacent to a number/date (not changing the
                // digits or unit) stays allowed.
                continue;
            }
            correction.protected = true;
            correction.protected_reason = Some(span.kind.reason().to_owned());
            break;
        }
    }
}

/// Count internal paragraph breaks (blank lines: two or more newlines separated
/// only by spaces/tabs).
fn count_paragraph_breaks(text: &str) -> usize {
    let mut normalized = String::with_capacity(text.len());
    normalize_whitespace_into(text, &mut normalized);
    let bytes = normalized.as_bytes();
    let mut count = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            let mut newlines = 1usize;
            let mut j = i + 1;
            while j < bytes.len() {
                match bytes[j] {
                    b'\n' => {
                        newlines += 1;
                        j += 1;
                    }
                    b' ' | b'\t' => j += 1,
                    _ => break,
                }
            }
            if newlines >= 2 {
                count += 1;
            }
            i = j;
        } else {
            i += 1;
        }
    }
    count
}

fn gap_allows_adjacent_duplicate(gap_tokens: &[Token<'_>]) -> bool {
    if gap_tokens.is_empty() {
        return false;
    }
    for token in gap_tokens {
        match token.kind {
            TokenKind::Whitespace => {
                if count_paragraph_breaks(token.text) > 0 {
                    return false;
                }
            }
            TokenKind::Punctuation => {
                if !token
                    .text
                    .chars()
                    .all(|ch| matches!(ch, ',' | ';' | '—' | '–' | '-'))
                {
                    return false;
                }
            }
            TokenKind::Word => return false,
        }
    }
    true
}

/// Find immediate repeated word pairs (such as `as, as` or `the the`) within
/// the same clause, returning `(lowercase_word, byte_start, byte_end)`.
fn adjacent_repeated_words(text: &str) -> Vec<(String, usize, usize)> {
    let tokens = tokenize(text);
    let mut repeats = Vec::new();
    let mut prev_word_index: Option<usize> = None;

    for (index, token) in tokens.iter().enumerate() {
        if token.kind != TokenKind::Word {
            continue;
        }
        if let Some(prev_idx) = prev_word_index {
            let prev = &tokens[prev_idx];
            if gap_allows_adjacent_duplicate(&tokens[prev_idx + 1..index]) {
                let prev_norm: String = prev
                    .text
                    .chars()
                    .map(normalize_char)
                    .flat_map(char::to_lowercase)
                    .collect();
                let curr_norm: String = token
                    .text
                    .chars()
                    .map(normalize_char)
                    .flat_map(char::to_lowercase)
                    .collect();
                if prev_norm == curr_norm && prev_norm.chars().any(char::is_alphabetic) {
                    repeats.push((curr_norm, prev.start, token.end));
                }
            }
        }
        prev_word_index = Some(index);
    }

    repeats
}

fn push_unique_warning(warnings: &mut Vec<String>, message: String) {
    if !warnings.iter().any(|existing| existing == &message) {
        warnings.push(message);
    }
}

/// Stage 5 deterministic sanity guards: reject edits that drop an internal
/// paragraph break or introduce an immediate repeated word (e.g. `as, as`).
pub fn apply_sanity_guards(original: &str, corrections: &mut [Correction]) {
    if corrections.is_empty() {
        return;
    }

    // 1) Dropped internal paragraph breaks.
    for correction in corrections.iter_mut() {
        if count_paragraph_breaks(&correction.orig)
            > count_paragraph_breaks(&correction.replacement)
        {
            correction.guard_rejected = true;
            push_unique_warning(
                &mut correction.warnings,
                "Drops an internal paragraph break.".to_owned(),
            );
        }
    }

    // 2) Introduced immediate repeated words (checked in rebuilt context so
    //    boundary repetitions like `as` + `, as` are caught too).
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

    let mut orig_counts: HashMap<String, usize> = HashMap::new();
    for (word, _, _) in adjacent_repeated_words(original) {
        *orig_counts.entry(word).or_insert(0) += 1;
    }
    let rebuilt_repeats = adjacent_repeated_words(&rebuilt);
    let mut rebuilt_counts: HashMap<String, usize> = HashMap::new();
    for (word, _, _) in &rebuilt_repeats {
        *rebuilt_counts.entry(word.clone()).or_insert(0) += 1;
    }

    for (word, span_start, span_end) in rebuilt_repeats {
        let orig_count = orig_counts.get(&word).copied().unwrap_or(0);
        let new_count = rebuilt_counts.get(&word).copied().unwrap_or(0);
        if new_count <= orig_count {
            continue;
        }
        let snippet = rebuilt[span_start..span_end].trim();
        let warning = format!("Introduces a repeated word (“{snippet}”).");
        for (correction, &(rep_start, rep_end)) in corrections.iter_mut().zip(ranges.iter()) {
            let touches = if rep_start == rep_end {
                span_start < rep_start && rep_start < span_end
            } else {
                span_start < rep_end && rep_start < span_end
            };
            if touches {
                correction.guard_rejected = true;
                push_unique_warning(&mut correction.warnings, warning.clone());
            }
        }
    }
}

fn is_deletion_stopword(word: &str) -> bool {
    matches!(
        word,
        "a" | "an"
            | "the"
            | "and"
            | "or"
            | "but"
            | "nor"
            | "yet"
            | "so"
            | "if"
            | "as"
            | "at"
            | "by"
            | "for"
            | "from"
            | "in"
            | "into"
            | "of"
            | "on"
            | "onto"
            | "to"
            | "with"
            | "about"
            | "that"
            | "this"
            | "these"
            | "those"
            | "which"
            | "who"
            | "whom"
            | "whose"
            | "where"
            | "when"
            | "while"
            | "is"
            | "am"
            | "are"
            | "was"
            | "were"
            | "be"
            | "been"
            | "being"
            | "have"
            | "has"
            | "had"
            | "do"
            | "does"
            | "did"
            | "will"
            | "would"
            | "shall"
            | "should"
            | "can"
            | "could"
            | "may"
            | "might"
            | "must"
            | "it"
            | "its"
            | "it's"
            | "he"
            | "him"
            | "his"
            | "she"
            | "her"
            | "hers"
            | "they"
            | "them"
            | "their"
            | "theirs"
            | "we"
            | "us"
            | "our"
            | "ours"
            | "you"
            | "your"
            | "yours"
            | "i"
            | "me"
            | "my"
            | "mine"
            | "well"
            | "also"
            | "now"
            | "then"
            | "just"
            | "very"
            | "really"
            | "quite"
            | "too"
            | "only"
            | "even"
            | "still"
            | "here"
            | "there"
            | "not"
            | "no"
    )
}

fn normalized_words(text: &str) -> Vec<String> {
    tokenize(text)
        .into_iter()
        .filter(|t| t.kind == TokenKind::Word)
        .map(|t| {
            t.text
                .chars()
                .map(normalize_char)
                .flat_map(char::to_lowercase)
                .collect()
        })
        .collect()
}

fn shares_word_stem(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let a_chars: Vec<char> = a.chars().filter(|c| c.is_alphabetic()).collect();
    let b_chars: Vec<char> = b.chars().filter(|c| c.is_alphabetic()).collect();
    let common = a_chars
        .iter()
        .zip(b_chars.iter())
        .take_while(|(x, y)| x == y)
        .count();
    common >= 4
}

fn is_immediate_phrase_duplicate(original: &str, start: usize, end: usize, words: &[String]) -> bool {
    if words.is_empty() {
        return false;
    }
    let before = normalized_words(&original[..start]);
    if before.len() >= words.len() && before[before.len() - words.len()..] == *words {
        return true;
    }
    let after = normalized_words(&original[end..]);
    after.len() >= words.len() && after[..words.len()] == *words
}

/// Content words dropped by a net-deletion hunk (net word loss >= 2).
///
/// Function/stop words, words retained under a shared stem in `replacement`
/// (e.g. `provided` -> `providing`), and verbatim immediate phrase duplicates
/// are excluded so only substantive phrase drops surface.
pub(crate) fn substantive_dropped_words(orig: &str, replacement: &str) -> Vec<String> {
    let orig_words = normalized_words(orig);
    let rep_words = normalized_words(replacement);
    if orig_words.len() < rep_words.len() + 2 {
        return Vec::new();
    }
    let mut dropped = Vec::new();
    for word in orig_words {
        if !word.chars().any(char::is_alphabetic) || is_deletion_stopword(&word) {
            continue;
        }
        if rep_words.iter().any(|rep| shares_word_stem(&word, rep)) {
            continue;
        }
        if !dropped.contains(&word) {
            dropped.push(word);
        }
    }
    dropped
}

/// True when a hunk drops at least two substantive content words (net loss of
/// at least two words). Used both for the informational warning chip and to
/// prioritise substantive deletions in the optional decision check.
pub(crate) fn is_substantive_deletion(orig: &str, replacement: &str) -> bool {
    substantive_dropped_words(orig, replacement).len() >= 2
}

/// Attach a lightweight informational warning chip (without auto-rejecting)
/// when an edit drops at least two substantive content words (for example
/// dropping `"or invested time"` from a list).
pub fn apply_substantive_deletion_warnings(original: &str, corrections: &mut [Correction]) {
    for correction in corrections.iter_mut() {
        let dropped = substantive_dropped_words(&correction.orig, &correction.replacement);
        if dropped.len() < 2 {
            continue;
        }
        let start = utf16_to_byte(original, correction.orig_start);
        let end = utf16_to_byte(original, correction.orig_end);
        let orig_words = normalized_words(&correction.orig);
        if start <= end
            && end <= original.len()
            && is_immediate_phrase_duplicate(original, start, end, &orig_words)
        {
            continue;
        }
        let shown: Vec<String> = dropped
            .iter()
            .take(4)
            .map(|word| format!("“{word}”"))
            .collect();
        let suffix = if dropped.len() > 4 { ", …" } else { "" };
        push_unique_warning(
            &mut correction.warnings,
            format!("Drops substantive words ({}{suffix}) — check meaning.", shown.join(", ")),
        );
    }
}

/// True when a newly introduced Stage E verification diagnostic represents a
/// substantive error/warning (Harper Spelling/Grammar/Agreement/WordOrder or
/// Vale error/warning) that should start the causing edit rejected.
///
/// Style and Suggestion diagnostics (such as `long-sentence`, `WeaselWords`,
/// `WordyPhrases`, `FillerPhrases`, unrequested `OxfordComma`, and Harper
/// Style/Enhancement/Readability suggestions) return `false` so they stay
/// informational warning chips without rejecting valid fixes.
pub fn is_substantive_verification_diagnostic(diagnostic: &Diagnostic) -> bool {
    if diagnostic.category == Category::Style
        || diagnostic.severity == DiagnosticSeverity::Suggestion
    {
        return false;
    }
    if let Some(rule) = diagnostic.rule.as_deref() {
        let lower = rule.to_ascii_lowercase();
        if lower.contains("oxfordcomma")
            || lower.contains("weasel")
            || lower.contains("wordy")
            || lower.contains("filler")
            || lower.contains("longsentence")
            || lower.contains("long-sentence")
            || lower.contains("long_sentence")
        {
            return false;
        }
    }
    match diagnostic.source {
        DiagnosticSource::Harper | DiagnosticSource::LanguageTool => {
            matches!(diagnostic.category, Category::Spelling | Category::Grammar)
                && matches!(
                    diagnostic.severity,
                    DiagnosticSeverity::Warning | DiagnosticSeverity::Error
                )
        }
        DiagnosticSource::Vale => matches!(
            diagnostic.severity,
            DiagnosticSeverity::Warning | DiagnosticSeverity::Error
        ),
    }
}

/// Group ordered correction hunks into aligned sentence groups (1..N original
/// sentences mapped to 1..M revised sentences).
///
/// Every hunk belongs to exactly one group in document order, and any hunk
/// spanning across a sentence boundary merges the touched original sentences
/// into one coherent group while leaving all hunk UTF-16 offsets untouched.
pub fn group_corrections_by_sentence(
    original: &str,
    corrections: &[Correction],
) -> Vec<SentenceGroup> {
    if corrections.is_empty() {
        return Vec::new();
    }
    let byte_sentences = sentence_spans(original);
    let utf16_sentences: Vec<(usize, usize)> = byte_sentences
        .iter()
        .map(|span| (byte_to_utf16(original, span.start), byte_to_utf16(original, span.end)))
        .collect();

    struct PendingGroup {
        start: usize,
        end: usize,
        ids: Vec<String>,
    }

    let mut groups: Vec<PendingGroup> = Vec::new();
    for correction in corrections {
        let c_start = correction.orig_start;
        let c_end = correction.orig_end;
        let mut span_start: Option<usize> = None;
        let mut span_end: Option<usize> = None;

        for &(s_start, s_end) in &utf16_sentences {
            let overlaps = if c_start == c_end {
                s_start <= c_start && c_start <= s_end
            } else {
                s_start < c_end && c_start < s_end
            };
            if overlaps {
                span_start = Some(span_start.map_or(s_start, |prev| prev.min(s_start)));
                span_end = Some(span_end.map_or(s_end, |prev| prev.max(s_end)));
            }
        }

        let (g_start, g_end) = match (span_start, span_end) {
            (Some(s), Some(e)) => (s.min(c_start), e.max(c_end)),
            _ => {
                // Hunk sits strictly between sentences (e.g. inter-sentence whitespace):
                // attach to the preceding sentence if available, otherwise the hunk itself.
                if let Some(&(s_start, s_end)) = utf16_sentences
                    .iter()
                    .rev()
                    .find(|&&(_, s_end)| s_end <= c_start)
                {
                    (s_start.min(c_start), s_end.max(c_end))
                } else {
                    (c_start, c_end)
                }
            }
        };

        if let Some(last) = groups.last_mut()
            && g_start <= last.end
        {
            last.start = last.start.min(g_start);
            last.end = last.end.max(g_end);
            last.ids.push(correction.id.clone());
        } else {
            groups.push(PendingGroup {
                start: g_start,
                end: g_end,
                ids: vec![correction.id.clone()],
            });
        }
    }

    groups
        .into_iter()
        .enumerate()
        .map(|(index, group)| {
            let byte_start = utf16_to_byte(original, group.start);
            let byte_end = utf16_to_byte(original, group.end);
            SentenceGroup {
                id: format!("sent-{}", index + 1),
                orig_start: group.start,
                orig_end: group.end,
                orig: original
                    .get(byte_start..byte_end)
                    .unwrap_or_default()
                    .to_owned(),
                correction_ids: group.ids,
            }
        })
        .collect()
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
            CorrectionState::Pending | CorrectionState::Accepted => {
                output.push_str(&correction.replacement);
            }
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

/// Re-lint the corrected text and attach warnings to the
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
        let substantive = is_substantive_verification_diagnostic(diagnostic);
        for (correction, (rep_start, rep_end)) in corrections.iter_mut().zip(ranges.iter()) {
            let start = byte_to_utf16(&rebuilt, *rep_start);
            let end = byte_to_utf16(&rebuilt, *rep_end);
            if spans_overlap(start, end, d_start, d_end) {
                push_unique_warning(&mut correction.warnings, diagnostic.message.clone());
                if substantive {
                    correction.guard_rejected = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lint::{DiagnosticSource, DiagnosticSuggestion};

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
        let result = diff_corrections(original, corrected, &[]);
        assert!(result.corrections.is_empty(), "{:?}", result.corrections);
        assert_eq!(resolve_output(original, &result.corrections, &[]), original);
    }

    #[test]
    fn line_ending_only_changes_are_ignored() {
        let original = "Line one\r\nLine two\rLine three\n";
        let corrected = "Line one\nLine two\nLine three\n";
        let result = diff_corrections(original, corrected, &[]);
        assert!(result.corrections.is_empty(), "{:?}", result.corrections);
        assert_eq!(resolve_output(original, &result.corrections, &[]), original);
    }

    #[test]
    fn typography_equal_tokens_keep_original_glyphs_around_a_real_change() {
        let original = "It’s teh “best” — really";
        let corrected = "It's the \"best\" - really";
        let result = diff_corrections(original, corrected, &[]);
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
        let result = diff_corrections(original, corrected, &[]);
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
        let result = diff_corrections(original, corrected, &[]);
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
        let result = diff_corrections(original, corrected, &[]);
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
        );
        assert_eq!(result.corrections.len(), 1, "{:?}", result.corrections);
        let correction = &result.corrections[0];
        assert_eq!(correction.orig, "ryzen asi");
        assert_eq!(correction.replacement, "Ryzen AI");
        assert_eq!((correction.orig_start, correction.orig_end), (0, 9));
        assert_eq!(correction.category, Category::Spelling);

        let split = diff_corrections("ryzen asi", "Ryzen AI", &[]);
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
        );
        assert_eq!(separate.corrections.len(), 2, "{:?}", separate.corrections);
    }

    #[test]
    fn hunks_separated_by_an_unchanged_word_stay_separate() {
        let original = "one two three";
        let corrected = "uno two tres";
        let result = diff_corrections(original, corrected, &[]);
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
        let deletion = diff_corrections(original, corrected, &[]);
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

        let insertion = diff_corrections(corrected, original, &[]);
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
        let result = diff_corrections(original, corrected, &diagnostics);
        assert_eq!(result.corrections.len(), 2, "{:?}", result.corrections);
        assert_eq!(result.corrections[0].category, Category::Spelling);
        assert_eq!(result.corrections[0].severity, CorrectionSeverity::Medium);
        assert_eq!(result.corrections[1].category, Category::Punctuation);
        assert_eq!(result.corrections[1].severity, CorrectionSeverity::Low);

        let capitalization =
            diff_corrections("hello world", "Hello world", &[]);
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
        );
        assert_eq!(style.corrections.len(), 1);
        assert_eq!(style.corrections[0].category, Category::Style);
        assert_eq!(style.corrections[0].severity, CorrectionSeverity::Low);

        let mut flagged = diagnostic(0, 4, Category::Style);
        flagged.severity = DiagnosticSeverity::Error;
        let high = diff_corrections("Good text", "Bad text", &[flagged]);
        assert_eq!(high.corrections[0].category, Category::Style);
        assert_eq!(high.corrections[0].severity, CorrectionSeverity::High);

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
    fn fixture_counts_match_the_light_rules() {
        let (_, original, corrected) = FIXTURES[2];
        let result = diff_corrections(original, corrected, &[]);
        assert_eq!(result.corrections.len(), 4, "{:?}", result.corrections);
        assert_eq!(result.added_words, 2);
        assert_eq!(result.removed_words, 2);
    }

    #[test]
    fn fixture_corrections_have_original_offsets_and_reject_cleanly() {
        for (name, original, corrected) in FIXTURES {
            let result = diff_corrections(original, corrected, &[]);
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
        let result = diff_corrections(original, corrected, &[]);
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
            let result = diff_corrections(original, corrected, &[]);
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
        let result = diff_corrections(original, corrected, &[]);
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
            let result = diff_corrections(original, corrected, &[]);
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
        let result = diff_corrections("teh cat", "the cat", &[]);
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
        let result = diff_corrections(original, corrected, &diagnostics);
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

    #[test]
    fn sentence_groups_align_single_multi_split_merge_and_unicode_edits() {
        // Two edits inside one sentence + one edit in a second sentence.
        let orig = "😀 Tiths is a sentince. Keep this one. Another typo her.";
        let corr = "😀 This is a sentence. Keep this one. Another typo here.";
        let result = diff_corrections(orig, corr, &[]);
        assert_eq!(result.groups.len(), 2, "{:?}", result.groups);
        assert_eq!(result.groups[0].orig, "😀 Tiths is a sentince.");
        assert_eq!(result.groups[0].correction_ids.len(), 2);
        assert_eq!(
            utf16_slice(orig, result.groups[0].orig_start, result.groups[0].orig_end),
            result.groups[0].orig
        );
        assert_eq!(result.groups[1].orig, "Another typo her.");
        assert_eq!(result.groups[1].correction_ids.len(), 1);
        assert_accept_all("sentence-groups", orig, corr, &result.corrections);

        // Merging two original sentences into one yields a single aligned group.
        let merge_orig = "It rained. We stayed in.";
        let merge_corr = "It rained, so we stayed in.";
        let merged = diff_corrections(merge_orig, merge_corr, &[]);
        assert_eq!(merged.groups.len(), 1, "{:?}", merged.groups);
        assert_eq!(merged.groups[0].orig, merge_orig);
        assert_accept_all("sentence-merge", merge_orig, merge_corr, &merged.corrections);

        // Splitting one run-on sentence into two yields a single aligned group.
        let split_orig = "We left early we missed the rain.";
        let split_corr = "We left early. We missed the rain.";
        let split = diff_corrections(split_orig, split_corr, &[]);
        assert_eq!(split.groups.len(), 1, "{:?}", split.groups);
        assert_eq!(split.groups[0].orig, split_orig);
        assert_accept_all("sentence-split", split_orig, split_corr, &split.corrections);
    }

    #[test]
    fn protected_guard_flags_code_urls_emails_and_numbers_dates_units() {
        // Inline and fenced code
        let code_orig = "Run `cargo test` and:\n```rust\nlet teh = 1;\n```\nDone.";
        let code_corr = "Run `cargo check` and:\n```rust\nlet the = 1;\n```\nDone.";
        let code_diff = diff_corrections(code_orig, code_corr, &[]);
        assert_eq!(code_diff.corrections.len(), 2, "{:?}", code_diff.corrections);
        assert!(code_diff.corrections.iter().all(|c| c.protected));
        assert_eq!(
            code_diff.corrections[0].protected_reason.as_deref(),
            Some("Inside code")
        );

        // URL and email
        let link_orig = "Visit https://example.com/teh or email alice@example.com for help.";
        let link_corr = "Visit https://example.com/the or email bob@example.com for help.";
        let link_diff = diff_corrections(link_orig, link_corr, &[]);
        assert_eq!(link_diff.corrections.len(), 2, "{:?}", link_diff.corrections);
        assert!(link_diff.corrections.iter().all(|c| c.protected));
        assert_eq!(
            link_diff.corrections[0].protected_reason.as_deref(),
            Some("Touches a URL or email address")
        );

        // Numbers, dates, currency and units
        let num_orig = "I want 1000 guineas on May 21, 2025, after the collapse of ‘86.";
        let num_corr = "I want a thousand guineas on May 22, 2025, after the collapse of 1986.";
        let num_diff = diff_corrections(num_orig, num_corr, &[]);
        assert!(
            num_diff.corrections.len() >= 3 && num_diff.corrections.iter().all(|c| c.protected),
            "{:?}",
            num_diff.corrections
        );
    }

    #[test]
    fn protected_guard_distinguishes_direct_quotes_from_outer_punctuation_contractions_and_scare_quotes() {
        // Direct quotation interior (US spelling inside quote) -> protected.
        let direct_orig = "She wrote, “The color of the center was gray.”";
        let direct_corr = "She wrote, “The colour of the centre was grey.”";
        let direct_diff = diff_corrections(direct_orig, direct_corr, &[]);
        assert_eq!(direct_diff.corrections.len(), 3, "{:?}", direct_diff.corrections);
        assert!(direct_diff.corrections.iter().all(|c| c.protected));
        assert_eq!(
            direct_diff.corrections[0].protected_reason.as_deref(),
            Some("Inside a direct quotation")
        );

        // Standalone dialogue and attributed short quotes (from cheese.txt style) -> protected.
        let dialogue_orig = "“Come in.”\n\n“Magic,” the piper answered. He asked, “How?”";
        let dialogue_corr = "“Step in.”\n\n“Sorcery,” the piper answered. He asked, “Why?”";
        let dialogue_diff = diff_corrections(dialogue_orig, dialogue_corr, &[]);
        assert_eq!(dialogue_diff.corrections.len(), 3, "{:?}", dialogue_diff.corrections);
        assert!(dialogue_diff.corrections.iter().all(|c| c.protected));

        // UK outer quote punctuation and comma before opening quote -> NOT protected.
        let outer_orig = "He said “It’s fine.”";
        let outer_corr = "He said, “It’s fine”.";
        let outer_diff = diff_corrections(outer_orig, outer_corr, &[]);
        assert!(!outer_diff.corrections.is_empty());
        assert!(
            outer_diff.corrections.iter().all(|c| !c.protected),
            "outer quote punctuation must not trigger protected guard: {:?}",
            outer_diff.corrections
        );

        // Contractions, plural possessives, elisions and scare quotes -> NOT protected.
        let scare_orig = "They’d called it ‘satire’ and a “dictatorship”, and ’tis in three days’ time they don’t care about teh mess.";
        let scare_corr = "They’d called it ‘parody’ and a “tyranny”, and ’tis in three days’ time they don’t care about the mess.";
        let scare_diff = diff_corrections(scare_orig, scare_corr, &[]);
        assert_eq!(scare_diff.corrections.len(), 3, "{:?}", scare_diff.corrections);
        assert!(
            scare_diff.corrections.iter().all(|c| !c.protected),
            "scare quotes and contractions must not trigger protected guard: {:?}",
            scare_diff.corrections
        );
    }

    #[test]
    fn protected_guard_flags_proper_nouns_and_diacritics_without_blocking_normal_fixes() {
        let orig = "Mateo Grgić met Adal in Torbay with some Obatzda. Grgić wrote about NATO. tiths is teh sentence.";
        let corr = "Mateo Grgic met Adam in Torquay with some obatzda. Grgic wrote about Nato. This is the sentence.";
        let diff = diff_corrections(orig, corr, &[]);
        for c in &diff.corrections {
            if matches!(c.orig.as_str(), "tiths" | "teh") {
                assert!(!c.protected, "ordinary typo should not be protected: {c:?}");
            } else {
                assert!(c.protected, "proper noun/diacritic should be protected: {c:?}");
            }
        }

        // Adding a possessive suffix to a proper noun keeps the stem intact -> NOT protected.
        let poss_orig = "Ahmed prose is sharp.";
        let poss_corr = "Ahmed’s prose is sharp.";
        let poss_diff = diff_corrections(poss_orig, poss_corr, &[]);
        assert_eq!(poss_diff.corrections.len(), 1);
        assert!(!poss_diff.corrections[0].protected, "{:?}", poss_diff.corrections);
    }

    #[test]
    fn sanity_guards_reject_introduced_repeated_words_and_dropped_paragraph_breaks() {
        // Introduced repeated word (`as, as`)
        let dup_orig = "Remembered almost solely as simply, like I said.";
        let dup_corr = "Remembered almost solely as, as, like I said.";
        let dup_diff = diff_corrections(dup_orig, dup_corr, &[]);
        assert!(
            dup_diff
                .corrections
                .iter()
                .any(|c| c.guard_rejected
                    && c.warnings
                        .iter()
                        .any(|w| w.contains("Introduces a repeated word") && w.contains("as, as"))),
            "{:?}",
            dup_diff.corrections
        );

        // Pre-existing repeated word stays unflagged when untouched.
        let existing_orig = "She knew that that was teh plan.";
        let existing_corr = "She knew that that was the plan.";
        let existing_diff = diff_corrections(existing_orig, existing_corr, &[]);
        assert_eq!(existing_diff.corrections.len(), 1);
        assert!(!existing_diff.corrections[0].guard_rejected);
        assert!(existing_diff.corrections[0].warnings.is_empty());

        // Dropped internal paragraph break
        let para_orig = "First paragraph.\n\nSecond paragraph.";
        let para_corr = "First paragraph. Second paragraph.";
        let para_diff = diff_corrections(para_orig, para_corr, &[]);
        assert_eq!(para_diff.corrections.len(), 1, "{:?}", para_diff.corrections);
        assert!(para_diff.corrections[0].guard_rejected);
        assert!(
            para_diff.corrections[0]
                .warnings
                .iter()
                .any(|w| w.contains("paragraph break")),
            "{:?}",
            para_diff.corrections[0].warnings
        );
    }

    #[test]
    fn substantive_verification_guard_rejects_errors_but_keeps_style_and_suggestions_informational() {
        let original = "The colour is nice and the list has apples, pears, and plums.";
        let corrected = "The color is very nice and the list has apples, pears and plums.";
        let mut diff = diff_corrections(original, corrected, &[]);
        let color_byte = corrected.find("color").unwrap();
        let very_byte = corrected.find("very").unwrap();
        let list_byte = corrected.find("apples, pears and plums").unwrap();

        let corrected_diagnostics = vec![
            // Substantive Harper spelling warning -> guard_rejected = true
            lint_diagnostic(
                DiagnosticSource::Harper,
                byte_to_utf16(corrected, color_byte),
                byte_to_utf16(corrected, color_byte + 5),
                Category::Spelling,
                "Did you mean `colour`?",
                DiagnosticSeverity::Warning,
                &[("colour", "colour")],
            ),
            // Style Vale rule (even if severity were warning) -> informational only
            Diagnostic {
                source: DiagnosticSource::Vale,
                start: byte_to_utf16(corrected, very_byte),
                end: byte_to_utf16(corrected, very_byte + 4),
                category: Category::Style,
                message: "Consider removing 'very'.".to_owned(),
                suggestions: Vec::new(),
                severity: DiagnosticSeverity::Warning,
                rule: Some("LocalProof.WeaselWords".to_owned()),
            },
            // Suggestion-level Vale OxfordComma -> informational only
            Diagnostic {
                source: DiagnosticSource::Vale,
                start: byte_to_utf16(corrected, list_byte),
                end: byte_to_utf16(corrected, list_byte + "apples, pears and plums".len()),
                category: Category::Punctuation,
                message: "Use the Oxford comma.".to_owned(),
                suggestions: Vec::new(),
                severity: DiagnosticSeverity::Suggestion,
                rule: Some("LocalProof.OxfordComma".to_owned()),
            },
        ];

        attach_verification_warnings(
            original,
            corrected,
            &[],
            &corrected_diagnostics,
            &mut diff.corrections,
        );

        let color = diff
            .corrections
            .iter()
            .find(|c| c.replacement == "color")
            .unwrap();
        assert!(color.guard_rejected, "{color:?}");
        assert_eq!(color.warnings, vec!["Did you mean `colour`?"]);

        let very = diff
            .corrections
            .iter()
            .find(|c| c.replacement.contains("very"))
            .unwrap();
        assert!(!very.guard_rejected, "Style lint must stay informational: {very:?}");
        assert_eq!(very.warnings, vec!["Consider removing 'very'."]);

        let comma = diff
            .corrections
            .iter()
            .find(|c| c.orig.contains(',') && c.replacement.is_empty())
            .unwrap();
        assert!(!comma.guard_rejected, "OxfordComma suggestion must stay informational: {comma:?}");
        assert_eq!(comma.warnings, vec!["Use the Oxford comma."]);

        // Substantive Vale error/warning (non-style) -> guard_rejected = true
        let vale_err = Diagnostic {
            source: DiagnosticSource::Vale,
            start: 0,
            end: 5,
            category: Category::Grammar,
            message: "Subject-verb agreement error.".to_owned(),
            suggestions: Vec::new(),
            severity: DiagnosticSeverity::Error,
            rule: Some("Custom.Agreement".to_owned()),
        };
        assert!(is_substantive_verification_diagnostic(&vale_err));
    }

    #[test]
    fn substantive_deletion_warning_flags_dropped_list_items_without_auto_rejecting() {
        let original = "You expect something in return for your time, be that skill or invested time, humor, an escape.";
        let corrected = "You expect something in return for your time, be that skill, humour, or an escape.";
        let diff = diff_corrections(original, corrected, &[]);
        let flagged: Vec<&Correction> = diff
            .corrections
            .iter()
            .filter(|c| {
                c.warnings
                    .iter()
                    .any(|w| w.contains("Drops substantive words"))
            })
            .collect();
        assert_eq!(flagged.len(), 1, "{:?}", diff.corrections);
        assert!(!flagged[0].guard_rejected);
        assert!(flagged[0].warnings[0].contains("“invested”"));
        assert!(flagged[0].warnings[0].contains("“time”"));

        // Function-word / inflection tightening and immediate duplicates stay quiet.
        let tightening = diff_corrections(
            "She wrote essays, where she provided original thought, in the current situation as it is now.",
            "She wrote essays, providing original thought, in the current situation.",
            &[],
        );
        assert!(
            tightening.corrections.iter().all(|c| c.warnings.is_empty()),
            "{:?}",
            tightening.corrections
        );

        let dup = diff_corrections(
            "A big red car, big red car rolled past.",
            "A big red car rolled past.",
            &[],
        );
        assert!(
            dup.corrections
                .iter()
                .all(|c| c.warnings.iter().all(|w| !w.contains("Drops substantive words"))),
            "{:?}",
            dup.corrections
        );
    }

    #[test]
    fn protected_span_config_disables_individual_categories_cleanly() {
        let orig = "He said, “We will meet at 10 kg near https://example.com with `foo_bar` in Paris.”";
        let corr = "He said, “We shall meet at 12 kg near https://example.org with `foo_baz` in Lyons.”";

        // Default: every edit is protected.
        let all_on = diff_corrections(orig, corr, &[]);
        assert!(all_on.corrections.iter().all(|c| c.protected));

        // Disabling only `quotes` lets dialogue prose ("will" -> "shall")
        // pass unflagged while numbers, URLs, code and proper nouns stay protected.
        let no_quotes = ProtectedSpansConfig {
            quotes: false,
            ..ProtectedSpansConfig::default()
        };
        let dialogue_open = diff_corrections_with_protected(orig, corr, &[], no_quotes);
        let will = dialogue_open
            .corrections
            .iter()
            .find(|c| c.orig == "will")
            .expect("expected will -> shall hunk");
        assert!(!will.protected, "quote interior should not be protected when quotes=false");

        for orig_word in ["10", "com", "foo_bar", "Paris"] {
            let matching = dialogue_open
                .corrections
                .iter()
                .find(|c| c.orig.contains(orig_word))
                .unwrap_or_else(|| panic!("expected hunk containing {orig_word}"));
            assert!(
                matching.protected,
                "expected {orig_word} to stay protected: {matching:?}"
            );
        }

        // Disabling all categories leaves every edit unprotected.
        let all_off = ProtectedSpansConfig {
            quotes: false,
            numbers: false,
            urls_and_emails: false,
            code: false,
            proper_nouns: false,
        };
        let open = diff_corrections_with_protected(orig, corr, &[], all_off);
        assert!(open.corrections.iter().all(|c| !c.protected));
    }
}
