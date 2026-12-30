//! Pure-Rust, note-only document consistency checks (Stage 6).
//!
//! Never modifies text. Flags:
//! - Inconsistent capitalisation of the same term (ignoring sentence starts)
//! - Inconsistent hyphenation of the same compound (hyphenated vs open/closed)
//! - Mixed UK `-ise`/`-yse` and `-ize`/`-yze` spellings
//! - Numeral vs spelled-out drift for the same noun pattern (`issue 10` vs `issue ten`)
//!
//! All offsets returned in [`Occurrence`] are UTF-16 code unit offsets.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::analysis::repetition::Occurrence;
use crate::analysis::stats::sentence_spans;
use crate::analysis::words::{Word, lowercase_word, words};
use crate::offsets::byte_to_utf16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub enum ConsistencyKind {
    Capitalisation,
    Hyphenation,
    SpellingVariant,
    NumeralStyle,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct ConsistencyNote {
    pub id: String,
    pub kind: ConsistencyKind,
    pub title: String,
    pub detail: String,
    /// Exact surface forms found in the text, used both for display and for
    /// highlighting in the output pane.
    pub variants: Vec<String>,
    pub occurrences: Vec<Occurrence>,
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

fn is_pure_alphabetic(word: &str) -> bool {
    let mut has_letter = false;
    for ch in word.chars() {
        if ch.is_alphabetic() {
            has_letter = true;
        } else if !matches!(ch, '\'' | '’' | '‘') {
            return false;
        }
    }
    has_letter
}

fn sentence_initial_word_starts(text: &str, all_words: &[Word<'_>]) -> HashSet<usize> {
    let mut starts = HashSet::new();
    for span in sentence_spans(text) {
        if let Some(first) = all_words
            .iter()
            .find(|w| w.start >= span.start && w.end <= span.end)
        {
            starts.insert(first.start);
        }
    }
    starts
}

fn format_variant_counts(counts: &BTreeMap<String, usize>) -> String {
    let mut entries: Vec<(&String, &usize)> = counts.iter().collect();
    entries.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    entries
        .into_iter()
        .map(|(form, count)| format!("“{form}” (×{count})"))
        .collect::<Vec<_>>()
        .join(" vs ")
}

fn detect_capitalisation(
    text: &str,
    all_words: &[Word<'_>],
    sentence_starts: &HashSet<usize>,
) -> Vec<ConsistencyNote> {
    // Key: lowercase base stem (without possessive suffix).
    // Value: map of exact mid-sentence surface casing -> byte spans.
    let mut by_term: BTreeMap<String, BTreeMap<String, Vec<(usize, usize)>>> = BTreeMap::new();

    for word in all_words {
        if sentence_starts.contains(&word.start) {
            continue;
        }
        let stem = strip_possessive(word.text);
        if stem.chars().count() < 2 || !is_pure_alphabetic(stem) {
            continue;
        }
        if stem.contains('\'') || stem.contains('’') || stem.contains('‘') {
            continue;
        }
        let key = lowercase_word(stem);
        if key == "i" {
            continue;
        }
        by_term
            .entry(key)
            .or_default()
            .entry(stem.to_owned())
            .or_default()
            .push((word.start, word.start + stem.len()));
    }

    let mut notes = Vec::new();
    for (key, forms) in by_term {
        if forms.len() < 2 {
            continue;
        }
        let counts: BTreeMap<String, usize> = forms
            .iter()
            .map(|(form, spans)| (form.clone(), spans.len()))
            .collect();
        let mut variants: Vec<String> = forms.keys().cloned().collect();
        variants.sort_by(|a, b| {
            counts[b]
                .cmp(&counts[a])
                .then_with(|| a.cmp(b))
        });
        let mut occurrences: Vec<Occurrence> = forms
            .values()
            .flat_map(|spans| spans.iter())
            .map(|&(start, end)| Occurrence {
                start: byte_to_utf16(text, start),
                end: byte_to_utf16(text, end),
            })
            .collect();
        occurrences.sort_by_key(|occ| (occ.start, occ.end));

        notes.push(ConsistencyNote {
            id: format!("cap:{key}"),
            kind: ConsistencyKind::Capitalisation,
            title: format!("Capitalisation: {}", variants.join(" / ")),
            detail: format!("Inconsistent casing mid-sentence: {}.", format_variant_counts(&counts)),
            variants,
            occurrences,
        });
    }
    notes
}

fn detect_hyphenation(
    text: &str,
    all_words: &[Word<'_>],
) -> Vec<ConsistencyNote> {
    // Collect hyphenated multi-part alphabetic compounds (e.g. `self-critique`).
    let mut hyphen_groups: BTreeMap<String, (Vec<String>, BTreeMap<String, Vec<(usize, usize)>>)> =
        BTreeMap::new();

    for word in all_words {
        if !word.text.contains('-') {
            continue;
        }
        let stem = strip_possessive(word.text);
        let parts: Vec<String> = stem
            .split('-')
            .map(lowercase_word)
            .collect();
        if parts.len() < 2
            || parts
                .iter()
                .any(|part| part.chars().count() < 2 || !part.chars().all(char::is_alphabetic))
        {
            continue;
        }
        let key = parts.join("-");
        let entry = hyphen_groups
            .entry(key)
            .or_insert_with(|| (parts, BTreeMap::new()));
        entry
            .1
            .entry(lowercase_word(stem))
            .or_default()
            .push((word.start, word.start + stem.len()));
    }

    if hyphen_groups.is_empty() {
        return Vec::new();
    }

    // Build lookup maps for closed forms (`parts.concat()`) and open forms (`parts` adjacent).
    let closed_to_key: HashMap<String, String> = hyphen_groups
        .iter()
        .map(|(key, (parts, _))| (parts.concat(), key.clone()))
        .collect();

    // Check closed single-word matches (e.g. `knickknacks` vs `knick-knacks`).
    for word in all_words {
        if word.text.contains('-') {
            continue;
        }
        let stem = strip_possessive(word.text);
        let lower = lowercase_word(stem);
        if let Some(key) = closed_to_key.get(&lower)
            && let Some((_, forms)) = hyphen_groups.get_mut(key)
        {
            forms
                .entry(lower)
                .or_default()
                .push((word.start, word.start + stem.len()));
        }
    }

    // Check open space-separated sequences (e.g. `self critique` vs `self-critique`).
    let keys_and_parts: Vec<(String, Vec<String>)> = hyphen_groups
        .iter()
        .map(|(key, (parts, _))| (key.clone(), parts.clone()))
        .collect();
    for (key, parts) in keys_and_parts {
        let len = parts.len();
        if all_words.len() < len {
            continue;
        }
        for start_idx in 0..=all_words.len() - len {
            let mut matched = true;
            for offset in 0..len {
                let w = &all_words[start_idx + offset];
                let stem = if offset + 1 == len {
                    strip_possessive(w.text)
                } else {
                    w.text
                };
                if lowercase_word(stem) != parts[offset] {
                    matched = false;
                    break;
                }
                if offset > 0 {
                    let prev = &all_words[start_idx + offset - 1];
                    let between = &text[prev.end..w.start];
                    if between.is_empty()
                        || !between.chars().all(|ch| ch == ' ' || ch == '\t')
                    {
                        matched = false;
                        break;
                    }
                }
            }
            if matched {
                let span_start = all_words[start_idx].start;
                let last_word = &all_words[start_idx + len - 1];
                let last_stem = strip_possessive(last_word.text);
                let span_end = last_word.start + last_stem.len();
                let open_form = parts.join(" ");
                if let Some((_, forms)) = hyphen_groups.get_mut(&key) {
                    forms
                        .entry(open_form)
                        .or_default()
                        .push((span_start, span_end));
                }
            }
        }
    }

    let mut notes = Vec::new();
    for (key, (_, forms)) in hyphen_groups {
        if forms.len() < 2 {
            continue;
        }
        let counts: BTreeMap<String, usize> = forms
            .iter()
            .map(|(form, spans)| (form.clone(), spans.len()))
            .collect();
        let mut variants: Vec<String> = forms.keys().cloned().collect();
        variants.sort_by(|a, b| counts[b].cmp(&counts[a]).then_with(|| a.cmp(b)));
        let mut occurrences: Vec<Occurrence> = forms
            .values()
            .flat_map(|spans| spans.iter())
            .map(|&(start, end)| Occurrence {
                start: byte_to_utf16(text, start),
                end: byte_to_utf16(text, end),
            })
            .collect();
        occurrences.sort_by_key(|occ| (occ.start, occ.end));

        notes.push(ConsistencyNote {
            id: format!("hyph:{key}"),
            kind: ConsistencyKind::Hyphenation,
            title: format!("Hyphenation: {}", variants.join(" / ")),
            detail: format!("Inconsistent compound form: {}.", format_variant_counts(&counts)),
            variants,
            occurrences,
        });
    }
    notes
}

/// Words ending in `-ise`/`-ize` (or inflections) that do NOT alternate between
/// UK `-ise` and US `-ize` (for example `exercise`, `surprise`, `size`, `prize`).
fn is_fixed_ise_or_ize_word(lower: &str) -> bool {
    const FIXED_STEMS: &[&str] = &[
        "advertis",
        "advis",
        "apprais",
        "appris",
        "aris",
        "baiz",
        "blaz",
        "bruis",
        "capsiz",
        "chastis",
        "chemis",
        "clockwis",
        "compromis",
        "compris",
        "concis",
        "cruis",
        "demis",
        "despis",
        "devis",
        "disguis",
        "enterpris",
        "excis",
        "exercis",
        "expertis",
        "franchis",
        "gaz",
        "glaz",
        "graz",
        "guis",
        "haz",
        "improvis",
        "incis",
        "likewis",
        "maiz",
        "maz",
        "merchandis",
        "nois",
        "otherwis",
        "paradis",
        "pois",
        "prais",
        "precis",
        "premis",
        "priz",
        "promis",
        "rais",
        "revis",
        "ris",
        "seiz",
        "siz",
        "supervis",
        "surpris",
        "televis",
        "tortois",
        "treatis",
        "turquois",
        "valis",
        "wis",
    ];
    // Strip common prefixes like `self-`, `over-`, `un-`, `re-` on hyphenated words.
    let base = lower.rsplit('-').next().unwrap_or(lower);
    FIXED_STEMS.iter().any(|stem| {
        base.starts_with(stem)
            && matches!(
                &base[stem.len()..],
                "e" | "ed" | "es" | "ing" | "er" | "ers" | "ation" | "ations" | "ement" | "ements"
            )
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IseVariant {
    Ise,
    Ize,
}

fn classify_ise_ize(lower: &str) -> Option<IseVariant> {
    let base = lower.rsplit('-').next().unwrap_or(lower);
    if base.chars().count() < 6 || !base.chars().all(char::is_alphabetic) {
        return None;
    }
    if is_fixed_ise_or_ize_word(lower) {
        return None;
    }
    for suffix in [
        "isation",
        "isations",
        "isement",
        "isements",
        "ising",
        "ised",
        "ises",
        "iser",
        "isers",
        "ise",
        "ysing",
        "ysed",
        "yses",
        "yse",
    ] {
        if base.ends_with(suffix) && base.len() > suffix.len() + 2 {
            return Some(IseVariant::Ise);
        }
    }
    for suffix in [
        "ization",
        "izations",
        "izement",
        "izements",
        "izing",
        "ized",
        "izes",
        "izer",
        "izers",
        "ize",
        "yzing",
        "yzed",
        "yzes",
        "yze",
    ] {
        if base.ends_with(suffix) && base.len() > suffix.len() + 2 {
            return Some(IseVariant::Ize);
        }
    }
    None
}

fn detect_ise_ize_mix(text: &str, all_words: &[Word<'_>]) -> Option<ConsistencyNote> {
    let mut ise_forms: BTreeSet<String> = BTreeSet::new();
    let mut ize_forms: BTreeSet<String> = BTreeSet::new();
    let mut spans: Vec<(usize, usize)> = Vec::new();

    for word in all_words {
        let stem = strip_possessive(word.text);
        let lower = lowercase_word(stem);
        match classify_ise_ize(&lower) {
            Some(IseVariant::Ise) => {
                ise_forms.insert(lower);
                spans.push((word.start, word.start + stem.len()));
            }
            Some(IseVariant::Ize) => {
                ize_forms.insert(lower);
                spans.push((word.start, word.start + stem.len()));
            }
            None => {}
        }
    }

    if ise_forms.is_empty() || ize_forms.is_empty() {
        return None;
    }

    let ise_list: Vec<String> = ise_forms.iter().cloned().collect();
    let ize_list: Vec<String> = ize_forms.iter().cloned().collect();
    let mut variants = ise_list.clone();
    variants.extend(ize_list.iter().cloned());

    let mut occurrences: Vec<Occurrence> = spans
        .into_iter()
        .map(|(start, end)| Occurrence {
            start: byte_to_utf16(text, start),
            end: byte_to_utf16(text, end),
        })
        .collect();
    occurrences.sort_by_key(|occ| (occ.start, occ.end));

    Some(ConsistencyNote {
        id: "spelling:ise-ize".to_owned(),
        kind: ConsistencyKind::SpellingVariant,
        title: "Mixed -ise / -ize spellings".to_owned(),
        detail: format!(
            "UK -ise forms ({}) mixed with -ize forms ({}).",
            ise_list.join(", "),
            ize_list.join(", ")
        ),
        variants,
        occurrences,
    })
}

fn is_spelled_number(word: &str) -> bool {
    matches!(
        word,
        "zero"
            | "one"
            | "two"
            | "three"
            | "four"
            | "five"
            | "six"
            | "seven"
            | "eight"
            | "nine"
            | "ten"
            | "eleven"
            | "twelve"
            | "thirteen"
            | "fourteen"
            | "fifteen"
            | "sixteen"
            | "seventeen"
            | "eighteen"
            | "nineteen"
            | "twenty"
            | "thirty"
            | "forty"
            | "fifty"
            | "sixty"
            | "seventy"
            | "eighty"
            | "ninety"
            | "hundred"
            | "thousand"
    )
}

fn is_ascii_numeral(word: &str) -> bool {
    !word.is_empty() && word.len() <= 4 && word.chars().all(|ch| ch.is_ascii_digit())
}

fn is_context_noun(word: &str) -> bool {
    if word.chars().count() < 3 || !word.chars().all(char::is_alphabetic) {
        return false;
    }
    !matches!(
        word,
        "the"
            | "and"
            | "for"
            | "with"
            | "from"
            | "into"
            | "onto"
            | "over"
            | "under"
            | "about"
            | "after"
            | "before"
            | "between"
            | "through"
            | "during"
            | "without"
            | "within"
            | "that"
            | "this"
            | "these"
            | "those"
            | "they"
            | "them"
            | "their"
            | "there"
            | "then"
            | "than"
            | "was"
            | "were"
            | "are"
            | "been"
            | "being"
            | "have"
            | "has"
            | "had"
            | "will"
            | "would"
            | "could"
            | "should"
            | "can"
            | "may"
            | "might"
            | "must"
            | "not"
            | "but"
            | "yet"
            | "nor"
            | "all"
            | "any"
            | "some"
            | "each"
            | "every"
            | "more"
            | "most"
            | "less"
            | "only"
            | "just"
            | "very"
            | "also"
            | "even"
            | "still"
            | "such"
            | "other"
            | "another"
            | "same"
            | "who"
            | "whom"
            | "whose"
            | "which"
            | "what"
            | "when"
            | "where"
            | "while"
            | "since"
            | "until"
            | "because"
            | "though"
            | "although"
            | "out"
            | "off"
            | "per"
            | "via"
            | "like"
            | "around"
            | "nearly"
            | "almost"
            | "least"
            | "first"
            | "second"
            | "third"
            | "last"
            | "next"
            | "previous"
    ) && !is_spelled_number(word)
}

fn singular_stem(word: &str) -> String {
    if word.len() > 4 && word.ends_with("ies") {
        format!("{}y", &word[..word.len() - 3])
    } else if word.len() > 3 && word.ends_with('s') && !word.ends_with("ss") {
        word[..word.len() - 1].to_owned()
    } else {
        word.to_owned()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum NumberPatternOrder {
    /// `<noun> <number>` (e.g. `issue 10` / `issue ten`)
    NounThenNumber,
    /// `<number> <noun>` (e.g. `10 years` / `ten years`)
    NumberThenNoun,
}

#[derive(Default)]
struct NumeralDriftBucket {
    numeral_forms: BTreeSet<String>,
    word_forms: BTreeSet<String>,
    spans: Vec<(usize, usize)>,
}

fn detect_numeral_drift(
    text: &str,
    all_words: &[Word<'_>],
) -> Vec<ConsistencyNote> {
    if all_words.len() < 2 {
        return Vec::new();
    }
    let mut buckets: BTreeMap<(NumberPatternOrder, String), NumeralDriftBucket> = BTreeMap::new();

    for i in 0..all_words.len() - 1 {
        let a = &all_words[i];
        let b = &all_words[i + 1];
        let between = &text[a.end..b.start];
        if between.is_empty() || !between.chars().all(|ch| ch == ' ' || ch == '\t') {
            continue;
        }
        let a_low = lowercase_word(strip_possessive(a.text));
        let b_low = lowercase_word(strip_possessive(b.text));
        let phrase = format!("{a_low} {b_low}");

        // Pattern 1: `<noun> <number>` (e.g. `issue 10` vs `issue ten`).
        if is_context_noun(&a_low) {
            if is_ascii_numeral(&b_low) {
                let bucket = buckets
                    .entry((NumberPatternOrder::NounThenNumber, singular_stem(&a_low)))
                    .or_default();
                bucket.numeral_forms.insert(phrase.clone());
                bucket.spans.push((a.start, b.end));
            } else if is_spelled_number(&b_low) {
                let bucket = buckets
                    .entry((NumberPatternOrder::NounThenNumber, singular_stem(&a_low)))
                    .or_default();
                bucket.word_forms.insert(phrase.clone());
                bucket.spans.push((a.start, b.end));
            }
        }

        // Pattern 2: `<number> <noun>` (e.g. `3 houses` vs `three houses`).
        if is_context_noun(&b_low) {
            if is_ascii_numeral(&a_low) {
                let bucket = buckets
                    .entry((NumberPatternOrder::NumberThenNoun, singular_stem(&b_low)))
                    .or_default();
                bucket.numeral_forms.insert(phrase.clone());
                bucket.spans.push((a.start, b.end));
            } else if is_spelled_number(&a_low) {
                let bucket = buckets
                    .entry((NumberPatternOrder::NumberThenNoun, singular_stem(&b_low)))
                    .or_default();
                bucket.word_forms.insert(phrase.clone());
                bucket.spans.push((a.start, b.end));
            }
        }
    }

    let mut notes = Vec::new();
    for ((order, noun), bucket) in buckets {
        if bucket.numeral_forms.is_empty() || bucket.word_forms.is_empty() {
            continue;
        }
        let numerals: Vec<String> = bucket.numeral_forms.into_iter().collect();
        let spelled: Vec<String> = bucket.word_forms.into_iter().collect();
        let mut variants = numerals.clone();
        variants.extend(spelled.iter().cloned());

        let mut occurrences: Vec<Occurrence> = bucket
            .spans
            .into_iter()
            .map(|(start, end)| Occurrence {
                start: byte_to_utf16(text, start),
                end: byte_to_utf16(text, end),
            })
            .collect();
        occurrences.sort_by_key(|occ| (occ.start, occ.end));

        let order_tag = match order {
            NumberPatternOrder::NounThenNumber => "after",
            NumberPatternOrder::NumberThenNoun => "before",
        };
        notes.push(ConsistencyNote {
            id: format!("num:{order_tag}:{noun}"),
            kind: ConsistencyKind::NumeralStyle,
            title: format!("Numbers with “{noun}”"),
            detail: format!(
                "Mixes numerals ({}) with spelled-out numbers ({}).",
                numerals.join(", "),
                spelled.join(", ")
            ),
            variants,
            occurrences,
        });
    }
    notes
}

/// Analyse `text` for document-wide consistency notes without altering it.
pub fn analyze(text: &str) -> Vec<ConsistencyNote> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let all_words = words(text);
    if all_words.is_empty() {
        return Vec::new();
    }
    let sentence_starts = sentence_initial_word_starts(text, &all_words);

    let mut notes = Vec::new();
    if let Some(ise_mix) = detect_ise_ize_mix(text, &all_words) {
        notes.push(ise_mix);
    }
    notes.extend(detect_numeral_drift(text, &all_words));
    notes.extend(detect_hyphenation(text, &all_words));
    notes.extend(detect_capitalisation(text, &all_words, &sentence_starts));
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16_slice(text: &str, occ: &Occurrence) -> String {
        let units: Vec<u16> = text.encode_utf16().collect();
        String::from_utf16(&units[occ.start..occ.end]).unwrap()
    }

    #[test]
    fn empty_or_consistent_text_produces_no_notes() {
        assert!(analyze("").is_empty());
        assert!(analyze("The dog ran. The cat slept. Issue ten was organised well.").is_empty());
    }

    #[test]
    fn detects_inconsistent_mid_sentence_capitalisation_without_sentence_start_false_positives() {
        let text = "The Piper arrived early. Later the piper left, and then the Piper returned.";
        let notes = analyze(text);
        let cap = notes
            .iter()
            .find(|n| n.kind == ConsistencyKind::Capitalisation)
            .expect("expected capitalisation note for Piper/piper");
        assert!(cap.variants.contains(&"Piper".to_owned()), "{cap:?}");
        assert!(cap.variants.contains(&"piper".to_owned()), "{cap:?}");
        assert_eq!(cap.occurrences.len(), 3);
        // Sentence-initial "The" vs mid-sentence "the" must NOT be flagged.
        assert!(
            notes
                .iter()
                .all(|n| !n.id.contains("the")),
            "sentence-initial capitalisation must be ignored: {notes:?}"
        );
    }

    #[test]
    fn detects_inconsistent_hyphenation_open_and_closed() {
        let text = "😀 He wrote a self-critique, then another self critique. She kept knick-knacks and knickknacks.";
        let notes = analyze(text);
        let hyph: Vec<&ConsistencyNote> = notes
            .iter()
            .filter(|n| n.kind == ConsistencyKind::Hyphenation)
            .collect();
        assert_eq!(hyph.len(), 2, "{hyph:?}");

        let sc = hyph.iter().find(|n| n.id == "hyph:self-critique").unwrap();
        assert!(sc.variants.contains(&"self-critique".to_owned()));
        assert!(sc.variants.contains(&"self critique".to_owned()));
        let sliced: Vec<String> = sc
            .occurrences
            .iter()
            .map(|occ| utf16_slice(text, occ))
            .collect();
        assert_eq!(sliced, vec!["self-critique", "self critique"]);

        let kk = hyph.iter().find(|n| n.id == "hyph:knick-knacks").unwrap();
        assert!(kk.variants.contains(&"knick-knacks".to_owned()));
        assert!(kk.variants.contains(&"knickknacks".to_owned()));
    }

    #[test]
    fn detects_mixed_ise_and_ize_spellings_while_ignoring_fixed_words() {
        // Fixed words like `exercise`, `surprise`, `size`, `prize` must not trigger.
        let fixed_only = "The exercise was a surprise of huge size and a great prize.";
        assert!(
            analyze(fixed_only)
                .iter()
                .all(|n| n.kind != ConsistencyKind::SpellingVariant)
        );

        let mixed = "They organised the paper, though his self-aggrandizing tone clashed.";
        let notes = analyze(mixed);
        let note = notes
            .iter()
            .find(|n| n.kind == ConsistencyKind::SpellingVariant)
            .expect("expected mixed -ise/-ize note");
        assert!(note.variants.contains(&"organised".to_owned()), "{note:?}");
        assert!(
            note.variants.contains(&"self-aggrandizing".to_owned()),
            "{note:?}"
        );
        assert_eq!(note.occurrences.len(), 2);
    }

    #[test]
    fn detects_numeral_vs_spelled_out_drift_for_same_pattern() {
        let text = "In issue ten they changed tack, and even amongst issue 10 it stood out. Three houses fell, though 2 houses survived.";
        let notes = analyze(text);
        let num: Vec<&ConsistencyNote> = notes
            .iter()
            .filter(|n| n.kind == ConsistencyKind::NumeralStyle)
            .collect();
        assert_eq!(num.len(), 2, "{num:?}");

        let issue = num.iter().find(|n| n.id == "num:after:issue").unwrap();
        assert!(issue.variants.contains(&"issue 10".to_owned()));
        assert!(issue.variants.contains(&"issue ten".to_owned()));

        let houses = num.iter().find(|n| n.id == "num:before:house").unwrap();
        assert!(houses.variants.contains(&"2 houses".to_owned()));
        assert!(houses.variants.contains(&"three houses".to_owned()));
    }
}
