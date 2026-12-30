//! Prompt construction for the Stage 3 copy-edit experiment.
//!
//! Variant (a) uses the app's current prompt builders unchanged. Variants
//! (b)–(g) replace the app's correction instruction with the editing
//! principles from `PLAN.md` and, for (c)–(g), edit one paragraph-group chunk
//! at a time with capped neighbouring paragraphs as read-only context.
//! The templates contain no sample text.

use proofread_lib::lint::{Category, Diagnostic};
use proofread_lib::llm::prompts as app_prompts;

use crate::hints::{HardFlag, HardSentenceHint};

pub const EDITING_PRINCIPLES: [&str; 8] = [
    "Fix errors of spelling, grammar and punctuation.",
    "Fix words that don't mean what the author evidently intends, and non-standard word forms.",
    "Use idiomatic prepositions and word combinations.",
    "Repair sentences that make the reader stumble: broken constructions, non-parallel lists, unclear pronouns, agreement and tense slips, misplaced phrases, tangled clause order.",
    "Remove words that only repeat what is already said.",
    "Keep the argument, opinions, tone, register, humour, profanity, deliberate repetition, fragments used for effect, lists without a final conjunction, quotations, titles, names and paragraph breaks.",
    "Don't swap a sound word for a synonym, add a cliché or smooth away a distinctive phrase. Every change must solve a problem. If the meaning is unclear, leave it.",
    "UK English. Leave text inside quotations and titles as written.",
];

const ASYNDETIC_LIST_RULE: &str = "Lists without a final conjunction are intentional. The Oxford comma rule applies only to lists that already have \"and\" or \"or\".";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    App,
    Dg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroundingMode {
    /// Standard Stage 2 grounding (spelling word-only, other hints as-is).
    Standard,
    /// No linter hints at all in the rewrite prompt.
    None,
    /// Only Spelling and Grammar locations; no replacement suggestions and no
    /// Style/WeaselWords/FillerPhrases rules.
    ErrorOnlyLocation,
}

impl Variant {
    pub const ALL: [Variant; 9] = [
        Variant::A,
        Variant::B,
        Variant::C,
        Variant::D,
        Variant::E,
        Variant::F,
        Variant::G,
        Variant::App,
        Variant::Dg,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Variant::A => "a",
            Variant::B => "b",
            Variant::C => "c",
            Variant::D => "d",
            Variant::E => "e",
            Variant::F => "f",
            Variant::G => "g",
            Variant::App => "app",
            Variant::Dg => "dg",
        }
    }

    pub fn folder(self) -> &'static str {
        match self {
            Variant::A => "a_current_whole",
            Variant::B => "b_principles_whole",
            Variant::C => "c_principles_chunked",
            Variant::D => "d_principles_chunked_no_hints",
            Variant::E => "e_principles_chunked_hard_hints",
            Variant::F => "f_principles_chunked_error_only",
            Variant::G => "g_principles_chunked_sparse",
            Variant::App => "app_full_chunk_no_hints",
            Variant::Dg => "dg_sparse_no_hints",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Variant::A => "current prompt, whole text",
            Variant::B => "editing principles, whole text",
            Variant::C => {
                "editing principles, ~400 words at a time, capped neighbouring paragraphs as read-only context"
            }
            Variant::D => "like (c), without linter hints (plus post-edit reconciliation)",
            Variant::E => "like (c), plus local hints for possibly hard sentences",
            Variant::F => "like (c), with error-only suggestion-free grounding",
            Variant::G => "like (c), with sentence-indexed sparse JSON edits",
            Variant::App => "current app prompt (d + asyndetic-list line, full-chunk rewrite, no hints)",
            Variant::Dg => "hybrid (d) + (g): app prompt without hints + sentence-indexed sparse JSON edits",
        }
    }

    pub fn uses_chunking(self) -> bool {
        matches!(
            self,
            Variant::C
                | Variant::D
                | Variant::E
                | Variant::F
                | Variant::G
                | Variant::App
                | Variant::Dg
        )
    }

    pub fn uses_sparse_edits(self) -> bool {
        matches!(self, Variant::G | Variant::Dg)
    }

    pub fn grounding_mode(self) -> GroundingMode {
        match self {
            Variant::D | Variant::App | Variant::Dg => GroundingMode::None,
            Variant::F => GroundingMode::ErrorOnlyLocation,
            Variant::A | Variant::B | Variant::C | Variant::E | Variant::G => {
                GroundingMode::Standard
            }
        }
    }

    pub fn from_id(id: &str) -> Option<Variant> {
        Variant::ALL.into_iter().find(|variant| variant.id() == id)
    }
}

pub fn editing_principles_text() -> String {
    let mut out = String::from("Editing principles:\n");
    for (index, principle) in EDITING_PRINCIPLES.iter().enumerate() {
        out.push_str(&format!("{}. {principle}\n", index + 1));
    }
    out
}

fn utf16_slice(text: &str, start: usize, end: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    if start >= end || end > units.len() {
        return String::new();
    }
    String::from_utf16_lossy(&units[start..end])
}

fn category_label(category: Category) -> &'static str {
    match category {
        Category::Grammar => "Grammar",
        Category::Spelling => "Spelling",
        Category::Punctuation => "Punctuation",
        Category::Capitalisation => "Capitalisation",
        Category::Style => "Style",
    }
}

fn format_diagnostic(diagnostic: &Diagnostic, text: &str, diagnostics: &[Diagnostic]) -> String {
    let span = utf16_slice(text, diagnostic.start, diagnostic.end);
    let label = category_label(diagnostic.category);
    if diagnostic.category == Category::Spelling {
        return format!("- [{label}] “{span}”");
    }
    let hide_suggestions = has_substantive_overlap(diagnostic, diagnostics);
    let replacements: Vec<&str> = if hide_suggestions {
        Vec::new()
    } else {
        diagnostic
            .suggestions
            .iter()
            .map(|suggestion| suggestion.replacement.as_str())
            .collect()
    };
    if replacements.is_empty() {
        format!("- [{label}] “{span}”: {}", diagnostic.message)
    } else {
        format!(
            "- [{label}] “{span}” → {}: {}",
            replacements.join(" / "),
            diagnostic.message
        )
    }
}

fn has_substantive_overlap(diagnostic: &Diagnostic, diagnostics: &[Diagnostic]) -> bool {
    diagnostic.category == Category::Capitalisation
        && diagnostics.iter().any(|other| {
            other.start == diagnostic.start
                && other.end == diagnostic.end
                && matches!(other.category, Category::Spelling | Category::Grammar)
        })
}

fn append_context(prompt: &mut String, context: &str) {
    let context = context.trim();
    if !context.is_empty() {
        prompt.push_str("\nUser rules (highest priority, follow exactly): ");
        prompt.push_str(context);
        prompt.push('\n');
    }
}

fn append_grounding(
    prompt: &mut String,
    mode: GroundingMode,
    text: &str,
    diagnostics: &[Diagnostic],
) {
    match mode {
        GroundingMode::None => {}
        GroundingMode::Standard => {
            if diagnostics.is_empty() {
                return;
            }
            prompt.push_str("\nA rule-based checker found these issues. Treat them as hints, not orders: judge each from context, ignore false positives, and choose your own fix if the suggestion is wrong. A capitalisation hint on an unrecognised word is not a fix: infer the intended word from the sentence rather than just capitalising it. The user rules take priority:\n");
            for diagnostic in diagnostics {
                prompt.push_str(&format_diagnostic(diagnostic, text, diagnostics));
                prompt.push('\n');
            }
        }
        GroundingMode::ErrorOnlyLocation => {
            let error_lines: Vec<String> = diagnostics
                .iter()
                .filter(|d| matches!(d.category, Category::Spelling | Category::Grammar))
                .map(|d| {
                    let span = utf16_slice(text, d.start, d.end);
                    format!("- [{}] “{span}”", category_label(d.category))
                })
                .collect();
            if error_lines.is_empty() {
                return;
            }
            prompt.push_str("\nA rule-based checker flagged these spans for possible spelling or grammar issues. Treat them as hints only: judge each from the full sentence, ignore false positives, and choose the intended wording yourself. The user rules take priority:\n");
            for line in error_lines {
                prompt.push_str(&line);
                prompt.push('\n');
            }
        }
    }
}

fn flag_label(flag: &HardFlag) -> String {
    match flag {
        HardFlag::VeryLong { words } => format!("very long ({words} words)"),
        HardFlag::ManyNominalisations { terms } => {
            format!("many nominalisations ({})", terms.join(", "))
        }
        HardFlag::StackedHedges { hedges } => {
            format!("stacked hedges ({})", hedges.join(", "))
        }
    }
}

pub fn append_hard_sentence_hints(prompt: &mut String, hints: &[HardSentenceHint]) {
    if hints.is_empty() {
        return;
    }
    prompt.push_str("\nLocal hints from simple heuristics (not orders): these sentences may be hard to read because they are very long, contain many nominalisations or stack hedges. They may be intentional; judge each in context and leave it unchanged unless an editing principle clearly requires a change:\n");
    for hint in hints {
        let flags: Vec<String> = hint.flags.iter().map(flag_label).collect();
        prompt.push_str(&format!(
            "- Sentence {}: {}: “{}”\n",
            hint.number,
            flags.join("; "),
            hint.sentence
        ));
    }
}

/// Build the system prompt for full-text / chunk-rewrite variants (b)–(f).
///
/// `text` is the editable text the diagnostics refer to (whole text for b, one
/// chunk for c–f). `hints` are only used by variant (e).
pub fn build_principles_system_prompt(
    variant: Variant,
    context: &str,
    text: &str,
    diagnostics: &[Diagnostic],
    hints: &[HardSentenceHint],
    strict: bool,
) -> String {
    debug_assert!(matches!(
        variant,
        Variant::B | Variant::C | Variant::D | Variant::E | Variant::F
    ));
    let mut prompt = String::new();
    prompt
        .push_str("You are a meticulous proofreader and editor. Language/dialect: English (UK).\n");
    if variant.uses_chunking() {
        prompt.push_str("Return ONLY the corrected editable text. No preamble, no explanations, no markdown fences, no quotation marks added around the text.\n");
    } else {
        prompt.push_str("Return ONLY the corrected text. No preamble, no explanations, no markdown fences, no quotation marks added around the text.\n");
    }
    if strict {
        prompt.push_str("Strict reminder: your previous reply included extra text or a code fence. Reply with the corrected text and nothing else.\n");
    }
    prompt.push_str("Preserve the author's meaning, voice, paragraph breaks, line breaks, em dashes and quotation style. Do not translate.\n");
    if variant.uses_chunking() {
        prompt.push_str("You are editing one part of a longer text. In the user message, <text> contains the editable section; <before> and <after>, when present, are neighbouring paragraphs supplied only as read-only context. Use them to understand the passage, but do not edit, quote or repeat them in your reply. Return only the corrected contents of <text>.\n");
    }
    prompt.push('\n');
    prompt.push_str(&editing_principles_text());
    prompt.push('\n');
    append_context(&mut prompt, context);
    append_grounding(&mut prompt, variant.grounding_mode(), text, diagnostics);
    if variant == Variant::E {
        append_hard_sentence_hints(&mut prompt, hints);
    }
    prompt
}

/// Build the system prompt for variant (g) / (dg): sentence-indexed sparse JSON edits.
#[cfg_attr(not(test), allow(dead_code))]
pub fn build_sparse_system_prompt(
    context: &str,
    text: &str,
    diagnostics: &[Diagnostic],
    strict: bool,
) -> String {
    build_sparse_system_prompt_with_mode(
        GroundingMode::Standard,
        false,
        context,
        text,
        diagnostics,
        strict,
    )
}

pub fn build_sparse_system_prompt_with_mode(
    grounding: GroundingMode,
    include_asyndetic_rule: bool,
    context: &str,
    text: &str,
    diagnostics: &[Diagnostic],
    strict: bool,
) -> String {
    let mut prompt = String::new();
    prompt
        .push_str("You are a meticulous proofreader and editor. Language/dialect: English (UK).\n");
    prompt.push_str("In the user message, <text> contains numbered sentences like [1] ..., [2] .... <before> and <after>, when present, are neighbouring paragraphs supplied only as read-only context; never edit, quote or return them.\n");
    prompt.push_str("Return ONLY a JSON object with this exact shape: {\"edits\":[{\"id\":1,\"text\":\"...\"}]}\n");
    prompt.push_str("Include ONLY sentences from <text> that actually need a change under the editing principles. Omit unchanged sentences. If no sentences need changes, return {\"edits\":[]}.\n");
    prompt.push_str("Each edit's \"id\" is the 1-based sentence number from <text>, and \"text\" is the full corrected sentence WITHOUT the [id] prefix. No preamble, no explanations, no markdown fences.\n");
    if strict {
        prompt.push_str("Strict reminder: your previous reply was not valid JSON or referenced an invalid sentence id. Reply with ONLY valid JSON matching {\"edits\":[{\"id\":1,\"text\":\"...\"}]} and valid ids from <text>.\n");
    }
    prompt.push_str("Preserve the author's meaning, voice, em dashes and quotation style. Do not translate.\n\n");
    prompt.push_str(&editing_principles_text());
    if include_asyndetic_rule {
        prompt.push('\n');
        prompt.push_str(ASYNDETIC_LIST_RULE);
        prompt.push('\n');
    }
    append_context(&mut prompt, context);
    append_grounding(&mut prompt, grounding, text, diagnostics);
    prompt
}

/// User message for a chunk with its capped neighbouring paragraphs as
/// read-only context.
pub fn build_chunk_user_message(text: &str, before: Option<&str>, after: Option<&str>) -> String {
    let mut message = String::new();
    if let Some(before) = before {
        message.push_str("<before>\n");
        message.push_str(before);
        message.push_str("\n</before>\n");
    }
    message.push_str("<text>\n");
    message.push_str(text);
    message.push_str("\n</text>");
    if let Some(after) = after {
        message.push_str("\n<after>\n");
        message.push_str(after);
        message.push_str("\n</after>");
    }
    message
}

/// Build the (system, user) pair for variant (a), using the app's builders.
pub fn build_current_whole_prompt(
    context: &str,
    text: &str,
    diagnostics: &[Diagnostic],
    strict: bool,
) -> (String, String) {
    let system = if strict {
        app_prompts::build_retry_system_prompt(context, true, text, diagnostics)
    } else {
        app_prompts::build_system_prompt(context, true, text, diagnostics)
    };
    (system, app_prompts::build_user_message(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proofread_lib::lint::{DiagnosticSource, DiagnosticSuggestion, Severity};

    fn make_diagnostic(
        category: Category,
        start: usize,
        end: usize,
        message: &str,
        replacement: Option<&str>,
    ) -> Diagnostic {
        Diagnostic {
            source: DiagnosticSource::Harper,
            start,
            end,
            category,
            message: message.to_owned(),
            suggestions: replacement
                .map(|r| {
                    vec![DiagnosticSuggestion {
                        label: r.to_owned(),
                        replacement: r.to_owned(),
                    }]
                })
                .unwrap_or_default(),
            severity: Severity::Warning,
            rule: None,
        }
    }

    #[test]
    fn principles_prompt_has_all_eight_principles_and_no_sample_text() {
        let diag = make_diagnostic(Category::Spelling, 0, 4, "not a word", Some("test"));
        let prompt = build_principles_system_prompt(
            Variant::B,
            "Use Oxford commas",
            "Dummy text.",
            &[diag],
            &[],
            false,
        );
        for principle in EDITING_PRINCIPLES {
            assert!(prompt.contains(principle), "{prompt}");
        }
        assert!(prompt.contains("lists without a final conjunction"), "{prompt}");
        assert!(
            prompt.contains("User rules (highest priority, follow exactly): Use Oxford commas")
        );
        assert!(prompt.contains("- [Spelling] “Dumm”"), "{prompt}");
        assert!(!prompt.contains("→ test"), "{prompt}");
        for sample in ["The Gadfly", "tiths", "later then", "scott-free", "layout"] {
            assert!(!prompt.contains(sample), "{prompt}");
        }
    }

    #[test]
    fn variant_f_keeps_only_spelling_and_grammar_locations_without_suggestions() {
        let text = "Dumm very text.";
        let diags = vec![
            make_diagnostic(Category::Spelling, 0, 4, "not a word", Some("Dumb")),
            make_diagnostic(Category::Style, 5, 9, "Consider removing 'very'.", None),
            make_diagnostic(Category::Grammar, 10, 14, "Use noun", Some("texts")),
        ];
        let prompt =
            build_principles_system_prompt(Variant::F, "", text, &diags, &[], false);
        assert!(prompt.contains("- [Spelling] “Dumm”"), "{prompt}");
        assert!(prompt.contains("- [Grammar] “text”"), "{prompt}");
        assert!(!prompt.contains("→"), "{prompt}");
        assert!(!prompt.contains("texts"), "{prompt}");
        assert!(!prompt.contains("Consider removing"), "{prompt}");
        assert!(!prompt.contains("Style"), "{prompt}");
    }

    #[test]
    fn variant_g_builds_sparse_json_prompt_with_no_sample_text() {
        let prompt = build_sparse_system_prompt("", "Dummy text.", &[], false);
        assert!(prompt.contains("{\"edits\":[{\"id\":1,\"text\":\"...\"}]}"), "{prompt}");
        assert!(prompt.contains("{\"edits\":[]}"), "{prompt}");
        for principle in EDITING_PRINCIPLES {
            assert!(prompt.contains(principle), "{prompt}");
        }
        for sample in ["The Gadfly", "tiths", "later then", "scott-free", "layout"] {
            assert!(!prompt.contains(sample), "{prompt}");
        }
    }

    #[test]
    fn chunk_prompt_marks_neighbours_read_only_and_d_omits_grounding() {
        let diag = make_diagnostic(Category::Spelling, 0, 4, "not a word", Some("test"));
        let grounded = build_principles_system_prompt(
            Variant::C,
            "",
            "Dummy text.",
            std::slice::from_ref(&diag),
            &[],
            false,
        );
        assert!(grounded.contains("read-only context"));
        assert!(grounded.contains("A rule-based checker found these issues."));
        assert!(grounded.contains("- [Spelling] “Dumm”"));

        let ungrounded =
            build_principles_system_prompt(Variant::D, "", "Dummy text.", &[diag], &[], false);
        assert!(!ungrounded.contains("A rule-based checker found these issues."));
        assert!(ungrounded.contains("<text>"));
        assert!(ungrounded.contains("read-only context"));
    }

    #[test]
    fn e_adds_hints_that_say_they_may_be_intentional() {
        let hints = vec![HardSentenceHint {
            number: 1,
            sentence: "A dummy sentence.".to_owned(),
            flags: vec![HardFlag::VeryLong { words: 40 }],
        }];
        let prompt =
            build_principles_system_prompt(Variant::E, "", "A dummy sentence.", &[], &hints, false);
        assert!(prompt.contains("They may be intentional"), "{prompt}");
        assert!(
            prompt.contains("Sentence 1: very long (40 words)"),
            "{prompt}"
        );
        assert!(prompt.contains("“A dummy sentence.”"), "{prompt}");
    }

    #[test]
    fn chunk_user_message_wraps_only_editable_text_without_neighbours() {
        assert_eq!(
            build_chunk_user_message("Editable.", None, None),
            "<text>\nEditable.\n</text>"
        );
        assert_eq!(
            build_chunk_user_message("Editable.", Some("Before."), Some("After.")),
            "<before>\nBefore.\n</before>\n<text>\nEditable.\n</text>\n<after>\nAfter.\n</after>"
        );
    }

    #[test]
    fn strict_prompts_include_the_strict_reminder() {
        let (_, _) = build_current_whole_prompt("", "Text.", &[], false);
        let strict = build_principles_system_prompt(Variant::B, "", "Text.", &[], &[], true);
        assert!(strict.contains("Strict reminder:"));
        let normal = build_principles_system_prompt(Variant::B, "", "Text.", &[], &[], false);
        assert!(!normal.contains("Strict reminder:"));
        let sparse_strict = build_sparse_system_prompt("", "Text.", &[], true);
        assert!(sparse_strict.contains("Strict reminder:"));
    }
}
