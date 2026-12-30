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

use crate::analysis::stats::sentence_spans;
use crate::lint::{
    Category, Diagnostic, DiagnosticSource, Severity as DiagnosticSeverity,
};
use crate::offsets::{byte_to_utf16, utf16_to_byte};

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
    /// True when the optional decision check judged the change unnecessary:
    /// the UI starts the card rejected and tags it "optional".
    #[serde(default)]
    pub optional: bool,
    /// New linter diagnostics found on the corrected text. Each string is the
    /// linter's message.
    #[serde(default)]
    pub warnings: Vec<String>,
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

/// Compute corrections between `original` and `corrected`.
///
/// Offsets are UTF-16 code unit offsets in `original`.
pub fn diff_corrections(
    original: &str,
    corrected: &str,
    diagnostics: &[Diagnostic],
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
            warnings: Vec::new(),
        });
    }

    let groups = group_corrections_by_sentence(original, &corrections);
    DiffResult {
        corrections,
        groups,
        added_words,
        removed_words,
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
}
