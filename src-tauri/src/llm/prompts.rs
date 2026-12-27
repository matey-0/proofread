//! Prompt construction. All model instructions live in this file.
//!
//! Each preset field maps to one sentence. `tests` below hold full prompt
//! snapshots; changing any prompt text requires updating those snapshots.

use serde::Serialize;
use serde_json::{Value, json};

use crate::analysis::repetition::RepetitionReviewItem;
use crate::analysis::voice::VoiceStats;
use crate::diff::Correction;
use crate::lint::{Category, Diagnostic};
use crate::presets::{CorrectionLevel, Formality, Language, Preset, ReadingLevel, WritingStyle};

pub fn language_name(language: Language) -> &'static str {
    match language {
        Language::EnGb => "English (UK)",
        Language::EnUs => "English (US)",
        Language::EnCa => "English (Canada)",
        Language::EnAu => "English (Australia)",
    }
}

pub fn correction_instruction(level: CorrectionLevel) -> &'static str {
    match level {
        CorrectionLevel::Light => {
            "Fix every clear error: typos, mistyped words (including ones that happen to form another word or acronym), capitalisation, run-on sentences, missing full stops and required commas. Do not add, remove or replace words except to fix a clear error. Do not rephrase, reorder or change word choice otherwise, and do not \"complete\" intentional stylistic constructions. If the text is already correct, return it unchanged. Lists without a final conjunction are intentional. The Oxford comma rule applies only to lists that already have \"and\" or \"or\". Do not simplify the text even when a reading level is set; only correct errors."
        }
        CorrectionLevel::Standard => {
            "Fix all errors and make small changes that improve clarity and readability. Keep sentence structure where it works."
        }
        CorrectionLevel::Comprehensive => {
            "Edit thoroughly, including style, tone, flow and concision, while keeping the author’s meaning."
        }
    }
}

pub fn formality_instruction(formality: Formality) -> &'static str {
    match formality {
        Formality::Standard => "Use a standard, neutral register.",
        Formality::Formal => "Use a formal, professional register.",
        Formality::Informal => "Use an informal, conversational register.",
    }
}

pub fn reading_level_instruction(level: ReadingLevel) -> Option<String> {
    match level {
        ReadingLevel::Std => None,
        ReadingLevel::C2 => Some("Do not simplify vocabulary or sentence structure.".to_owned()),
        ReadingLevel::A1
        | ReadingLevel::A2
        | ReadingLevel::B1
        | ReadingLevel::B2
        | ReadingLevel::C1 => Some(format!(
            "Prefer vocabulary and structures appropriate to CEFR {level:?}."
        )),
    }
}

pub fn writing_style_instruction(style: WritingStyle) -> &'static str {
    match style {
        WritingStyle::General => "Keep a general-purpose style suitable for any audience.",
        WritingStyle::Academic => {
            "Use an academic register: precise, evidence-oriented and restrained."
        }
        WritingStyle::Business => "Use a clear, professional business style.",
        WritingStyle::Casual => "Keep a casual, relaxed tone.",
        WritingStyle::Creative => {
            "Allow creative expression and vivid phrasing without changing meaning."
        }
        WritingStyle::Email => "Write like a clear, courteous email.",
    }
}

/// Temperature by correction level, overridable per preset.
pub fn temperature_for(preset: &Preset) -> f64 {
    if let Some(temperature) = preset.temperature {
        return temperature;
    }
    match preset.correction_level {
        CorrectionLevel::Light => 0.1,
        CorrectionLevel::Standard => 0.3,
        CorrectionLevel::Comprehensive => 0.5,
    }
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

fn format_diagnostic(diagnostic: &Diagnostic, text: &str, hide_suggestions: bool) -> String {
    let span = utf16_slice(text, diagnostic.start, diagnostic.end);
    let label = category_label(diagnostic.category);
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

/// True when a different diagnostic on the same span is a substantive
/// spelling or grammar finding. A naive capitalisation suggestion on such a
/// span must never be shown as the fix.
fn has_substantive_overlap(diagnostic: &Diagnostic, diagnostics: &[Diagnostic]) -> bool {
    diagnostic.category == Category::Capitalisation
        && diagnostics.iter().any(|other| {
            other.start == diagnostic.start
                && other.end == diagnostic.end
                && matches!(other.category, Category::Spelling | Category::Grammar)
        })
}

/// Build the system prompt for a preset, optionally grounding it with the
/// diagnostics found by the rule-based checkers.
pub fn build_system_prompt(preset: &Preset, text: &str, diagnostics: &[Diagnostic]) -> String {
    build_system_prompt_inner(preset, text, diagnostics, false)
}

/// Stricter variant used for the single retry when a model wrapped its answer
/// in fences, added a preamble or changed the length too much.
pub fn build_retry_system_prompt(
    preset: &Preset,
    text: &str,
    diagnostics: &[Diagnostic],
) -> String {
    build_system_prompt_inner(preset, text, diagnostics, true)
}

fn build_system_prompt_inner(
    preset: &Preset,
    text: &str,
    diagnostics: &[Diagnostic],
    strict: bool,
) -> String {
    let mut prompt = String::new();
    prompt.push_str("You are a meticulous proofreader and editor. Language/dialect: ");
    prompt.push_str(language_name(preset.language));
    prompt.push_str(".\n");
    prompt.push_str("Return ONLY the corrected text. No preamble, no explanations, no markdown fences, no quotation marks added around the text.\n");
    if strict {
        prompt.push_str("Strict reminder: your previous reply included extra text or a code fence. Reply with the corrected text and nothing else.\n");
    }
    prompt.push_str("Preserve the author's meaning, voice, paragraph breaks, line breaks, em dashes and quotation style. Do not translate.\n\n");

    prompt.push_str("Correction level: ");
    prompt.push_str(correction_instruction(preset.correction_level));
    prompt.push('\n');
    prompt.push_str("Formality: ");
    prompt.push_str(formality_instruction(preset.formality));
    prompt.push('\n');
    if let Some(reading_level) = reading_level_instruction(preset.reading_level) {
        prompt.push_str("Target reading level: ");
        prompt.push_str(&reading_level);
        prompt.push('\n');
    }
    prompt.push_str("Writing style: ");
    prompt.push_str(writing_style_instruction(preset.writing_style));
    prompt.push('\n');

    let context = preset.context.trim();
    if !context.is_empty() {
        prompt.push_str("\nUser rules (highest priority, follow exactly): ");
        prompt.push_str(context);
        prompt.push('\n');
    }

    if preset.ground_with_linters && !diagnostics.is_empty() {
        prompt.push_str("\nA rule-based checker found these issues. Treat them as hints, not orders: judge each from context, ignore false positives, and choose your own fix if the suggestion is wrong. A capitalisation hint on an unrecognised word is not a fix: infer the intended word from the sentence rather than just capitalising it. The user rules take priority:\n");
        for diagnostic in diagnostics {
            let hide_suggestions = has_substantive_overlap(diagnostic, diagnostics);
            prompt.push_str(&format_diagnostic(diagnostic, text, hide_suggestions));
            prompt.push('\n');
        }
    }

    prompt
}

/// Build the user message: the raw text wrapped in a `<text>` element.
pub fn build_user_message(text: &str) -> String {
    format!("<text>\n{text}\n</text>")
}

/// System prompt for the on-demand Statistics tab readability assessment.
/// The prompt defines the score bands and asks the model to weigh vocabulary,
/// allusion, syntax and reader demands rather than sentence length alone.
pub const READABILITY_SYSTEM_PROMPT: &str = "\
You are a readability analyst. Assess the reading level and complexity of the text.
Return ONLY a JSON object with this exact shape:
{\"level\":\"elementary|middle|high|college|graduate\",\"score\":0}
level must be exactly one of: elementary, middle, high, college, graduate.
score must be an integer from 0 to 100. Choose the level that matches the score band:
- elementary: 0-29
- middle: 30-44
- high: 45-59
- college: 60-79
- graduate: 80-100
Judge vocabulary, allusion, syntax and the demands on the reader, not just sentence length.
Use the whole scale so texts within a band are ordered by their demands.
Do not rewrite the text. Do not add markdown fences or commentary.";

pub fn build_readability_system_prompt() -> String {
    READABILITY_SYSTEM_PROMPT.to_owned()
}

/// JSON schema for the readability assessment `response_format`.
pub fn readability_response_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["level", "score"],
        "properties": {
            "level": {
                "type": "string",
                "enum": ["elementary", "middle", "high", "college", "graduate"],
                "description": "The reading level matching the score band."
            },
            "score": {
                "type": "integer",
                "minimum": 0,
                "maximum": 100,
                "description": "Complexity score from 0 to 100."
            }
        }
    })
}

/// System prompt for the on-demand Repetition tab review pass.
pub const REPETITION_SYSTEM_PROMPT: &str = "\
You are a repetition analyst reviewing repeated words and phrases flagged by a rule-based checker.
You receive JSON listing each repeated item with its id, kind, term, count, severity and the sentences where it appears.
Decide for each item whether the repetition is intentional or distracting.
Intentional means the repetition serves rhetoric, rhythm, emphasis or structure, or is a necessary term with no natural substitute.
Distracting means the repetition is accidental, weakens clarity or could easily be varied.
Return ONLY a JSON object with this exact shape:
{\"items\":[{\"id\":\"string\",\"verdict\":\"intentional|distracting\",\"reason\":\"string\"}]}
verdict must be exactly intentional or distracting.
reason is one concise sentence explaining the verdict.
Include exactly one entry for every id supplied by the user, using the exact id strings.
Do not rewrite the text. Do not add markdown fences or commentary.";

pub fn build_repetition_system_prompt() -> String {
    REPETITION_SYSTEM_PROMPT.to_owned()
}

/// User message for the Repetition pass: JSON listing the repeated items and
/// the sentences each appears in.
pub fn build_repetition_user_message(items: &[RepetitionReviewItem]) -> String {
    #[derive(Serialize)]
    struct ReviewRequest<'a> {
        items: &'a [RepetitionReviewItem],
    }
    serde_json::to_string(&ReviewRequest { items })
        .unwrap_or_else(|_| "{\"items\":[]}".to_owned())
}

/// JSON schema for the Repetition review `response_format`.
pub fn repetition_response_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["items"],
        "properties": {
            "items": {
                "type": "array",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["id", "verdict", "reason"],
                    "properties": {
                        "id": {
                            "type": "string",
                            "description": "The exact item id supplied by the user."
                        },
                        "verdict": {
                            "type": "string",
                            "enum": ["intentional", "distracting"],
                            "description": "Whether the repetition is intentional or distracting."
                        },
                        "reason": {
                            "type": "string",
                            "description": "One concise sentence explaining the verdict."
                        }
                    }
                }
            }
        }
    })
}

/// System prompt for the on-demand Style tab tone analysis.
pub fn build_style_system_prompt(preset: &Preset) -> String {
    format!(
        "You are a writing-style analyst. Language/dialect: {}.
Analyse the tone of the text and the voice statistics supplied by the app. Return ONLY a JSON object with this exact shape:
{{\"tone\":{{\"label\":\"informal|neutral|formal\",\"description\":\"string\"}},\"voiceNote\":\"string\"}}
tone.label must be exactly one lowercase word: informal, neutral or formal.
tone.description is one concise sentence explaining the overall tone and citing specific features from the text (for example its words, phrasing, punctuation or sentence structure).
voiceNote is one concise sentence about the active/passive voice mix. Treat the supplied percentages as authoritative and do not invent different numbers.
Do not rewrite the text. Do not add markdown fences or commentary.",
        language_name(preset.language)
    )
}

/// User message for the Style pass: the text plus locally computed voice stats.
pub fn build_style_user_message(text: &str, voice: &VoiceStats) -> String {
    format!(
        "{}\nLocal voice statistics from the app: Active {:.1}%, Passive {:.1}%.",
        build_user_message(text),
        voice.active_percent,
        voice.passive_percent
    )
}

/// System prompt for the non-blocking Stage D explanation pass.
pub fn build_explanation_system_prompt(preset: &Preset) -> String {
    format!(
        "You are a meticulous editor summarising proofreading changes. Language/dialect: {}.
Return ONLY a JSON object with this exact shape:
{{\"summary\":\"string\",\"reasons\":[{{\"hunkId\":\"string\",\"reason\":\"string\"}}]}}
summary is one concise sentence describing the overall changes.
reasons lists one short reason for each hunk id explaining what changed and why. Use the exact hunkId strings supplied by the user and omit hunks that need no reason.
Do not rewrite the text. Do not add markdown fences or commentary.",
        language_name(preset.language)
    )
}

/// User message for the explanation pass: the ordered list of correction hunks.
pub fn build_explanation_user_message(corrections: &[Correction]) -> String {
    let mut prompt = String::from("Hunks to explain:\n");
    if corrections.is_empty() {
        prompt.push_str("(none)\n");
        return prompt;
    }
    for correction in corrections {
        let orig = serde_json::to_string(&correction.orig)
            .unwrap_or_else(|_| format!("{:?}", correction.orig));
        let replacement = serde_json::to_string(&correction.replacement)
            .unwrap_or_else(|_| format!("{:?}", correction.replacement));
        prompt.push_str(&format!(
            "- hunkId: {} | category: {} | {orig} -> {replacement}\n",
            correction.id,
            category_label(correction.category)
        ));
    }
    prompt
}

/// Tiny yes/no probe sent by the Settings Test button. Uses only the fields
/// shared by System One servers: `model`, `state` and one `noul` question.
pub const PROBE_STATE: &str = "The sky is blue.";
pub const PROBE_QUESTION_ID: &str = "check";
pub const PROBE_INSTRUCTIONS: &str = "Is the sky blue?";

/// Build the single `noul` question used by the Settings Test button.
pub fn build_probe_questions() -> Value {
    json!({
        PROBE_QUESTION_ID: {
            "type": "noul",
            "instructions": PROBE_INSTRUCTIONS,
        }
    })
}

/// Decision question for the Light correction level.
pub const LIGHT_DECISION_QUESTION: &str = "Would the original be marked as an error by a careful editor who respects the author's style? Answer no if the change is only a preference.";

/// Decision question for the Standard correction level.
pub const STANDARD_DECISION_QUESTION: &str =
    "Is the proposed version clearly easier to read while keeping the author's meaning and voice?";

/// Decision question for the Comprehensive correction level.
pub const COMPREHENSIVE_DECISION_QUESTION: &str =
    "Does the proposed version change what the author means?";

/// Backwards-compatible alias for the original single question.
pub const DECISION_QUESTION: &str = LIGHT_DECISION_QUESTION;

pub fn decision_question(level: CorrectionLevel) -> &'static str {
    match level {
        CorrectionLevel::Light => LIGHT_DECISION_QUESTION,
        CorrectionLevel::Standard => STANDARD_DECISION_QUESTION,
        CorrectionLevel::Comprehensive => COMPREHENSIVE_DECISION_QUESTION,
    }
}

/// One correction's original and changed sentence context for the optional
/// decision check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionPromptItem {
    pub id: String,
    pub original_sentence: String,
    pub changed_sentence: String,
}

/// JSON state sent to the System One decision endpoint for a batch of changes.
pub fn build_decision_state(items: &[DecisionPromptItem]) -> String {
    #[derive(Serialize)]
    struct DecisionState<'a> {
        changes: &'a [DecisionPromptItem],
    }
    serde_json::to_string(&DecisionState { changes: items })
        .unwrap_or_else(|_| "{\"changes\":[]}".to_owned())
}

/// Instructions for one `noul` decision question at the given correction level.
pub fn decision_instructions(level: CorrectionLevel, id: &str) -> String {
    format!(
        "{}\n\nJudge change “{id}” using its originalSentence and changedSentence in the state.",
        decision_question(level)
    )
}

/// Build the `questions` map for the System One decision endpoint.
pub fn build_decision_questions(items: &[DecisionPromptItem], level: CorrectionLevel) -> Value {
    let mut questions = serde_json::Map::new();
    for item in items {
        questions.insert(
            item.id.clone(),
            json!({
                "type": "noul",
                "instructions": decision_instructions(level, &item.id),
            }),
        );
    }
    Value::Object(questions)
}

/// JSON schema for the Style pass `response_format`.
pub fn style_response_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["tone", "voiceNote"],
        "properties": {
            "tone": {
                "type": "object",
                "additionalProperties": false,
                "required": ["label", "description"],
                "properties": {
                    "label": {
                        "type": "string",
                        "enum": ["informal", "neutral", "formal"],
                        "description": "One lowercase word naming the overall tone: informal, neutral or formal."
                    },
                    "description": {
                        "type": "string",
                        "description": "One concise sentence explaining the overall tone and citing specific features from the text."
                    }
                }
            },
            "voiceNote": {
                "type": "string",
                "description": "One concise sentence about the active/passive voice mix."
            }
        }
    })
}

/// JSON schema for the Stage D explanation pass `response_format`.
pub fn explanation_response_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["summary", "reasons"],
        "properties": {
            "summary": {
                "type": "string",
                "description": "One concise sentence describing the overall changes."
            },
            "reasons": {
                "type": "array",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["hunkId", "reason"],
                    "properties": {
                        "hunkId": {
                            "type": "string",
                            "description": "The exact hunk id from the input list."
                        },
                        "reason": {
                            "type": "string",
                            "description": "One short reason explaining the change."
                        }
                    }
                }
            }
        }
    })
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use crate::diff::{Correction, CorrectionSeverity};
    use crate::lint::{DiagnosticSource, DiagnosticSuggestion, Severity};

    fn sample_diagnostic() -> Diagnostic {
        Diagnostic {
            source: DiagnosticSource::Harper,
            start: 8,
            end: 11,
            category: Category::Spelling,
            message: "‘teh’ is a common misspelling of ‘the’.".to_owned(),
            suggestions: vec![DiagnosticSuggestion {
                label: "the".to_owned(),
                replacement: "the".to_owned(),
            }],
            severity: Severity::Warning,
            rule: None,
        }
    }

    #[test]
    fn system_prompt_snapshot_default_preset_with_grounding() {
        let preset = Preset::default();
        let prompt = build_system_prompt(&preset, "This is teh best.", &[sample_diagnostic()]);
        let expected = "\
You are a meticulous proofreader and editor. Language/dialect: English (UK).
Return ONLY the corrected text. No preamble, no explanations, no markdown fences, no quotation marks added around the text.
Preserve the author's meaning, voice, paragraph breaks, line breaks, em dashes and quotation style. Do not translate.

Correction level: Fix every clear error: typos, mistyped words (including ones that happen to form another word or acronym), capitalisation, run-on sentences, missing full stops and required commas. Do not add, remove or replace words except to fix a clear error. Do not rephrase, reorder or change word choice otherwise, and do not \"complete\" intentional stylistic constructions. If the text is already correct, return it unchanged. Lists without a final conjunction are intentional. The Oxford comma rule applies only to lists that already have \"and\" or \"or\". Do not simplify the text even when a reading level is set; only correct errors.
Formality: Use a standard, neutral register.
Target reading level: Do not simplify vocabulary or sentence structure.
Writing style: Keep a general-purpose style suitable for any audience.

User rules (highest priority, follow exactly): Use Oxford commas

A rule-based checker found these issues. Treat them as hints, not orders: judge each from context, ignore false positives, and choose your own fix if the suggestion is wrong. A capitalisation hint on an unrecognised word is not a fix: infer the intended word from the sentence rather than just capitalising it. The user rules take priority:
- [Spelling] “teh” → the: ‘teh’ is a common misspelling of ‘the’.
";
        assert_eq!(prompt, expected);
    }

    #[test]
    fn system_prompt_snapshot_standard_formal_academic_without_grounding() {
        let mut preset = Preset::default();
        preset.language = Language::EnUs;
        preset.formality = Formality::Formal;
        preset.reading_level = ReadingLevel::B1;
        preset.writing_style = WritingStyle::Academic;
        preset.correction_level = CorrectionLevel::Standard;
        preset.context = "Avoid contractions".to_owned();
        preset.ground_with_linters = false;

        let prompt = build_system_prompt(&preset, "Some text.", &[sample_diagnostic()]);
        let expected = "\
You are a meticulous proofreader and editor. Language/dialect: English (US).
Return ONLY the corrected text. No preamble, no explanations, no markdown fences, no quotation marks added around the text.
Preserve the author's meaning, voice, paragraph breaks, line breaks, em dashes and quotation style. Do not translate.

Correction level: Fix all errors and make small changes that improve clarity and readability. Keep sentence structure where it works.
Formality: Use a formal, professional register.
Target reading level: Prefer vocabulary and structures appropriate to CEFR B1.
Writing style: Use an academic register: precise, evidence-oriented and restrained.

User rules (highest priority, follow exactly): Avoid contractions
";
        assert_eq!(prompt, expected);
    }

    #[test]
    fn standard_reading_level_omits_the_reading_level_line() {
        let mut preset = Preset::default();
        preset.reading_level = ReadingLevel::Std;
        preset.context = String::new();
        let prompt = build_system_prompt(&preset, "Text.", &[]);
        assert!(!prompt.contains("Target reading level:"));
        assert!(!prompt.contains("User rules"));
        assert!(prompt.contains("Correction level:"));
    }

    #[test]
    fn light_level_rule_forbids_simplifying_even_at_low_reading_levels() {
        let mut preset = Preset::default();
        preset.correction_level = CorrectionLevel::Light;
        preset.reading_level = ReadingLevel::A2;
        let prompt = build_system_prompt(&preset, "Text.", &[]);
        assert!(
            prompt.contains(
                "Do not simplify the text even when a reading level is set; only correct errors."
            ),
            "{prompt}"
        );
        assert!(prompt.contains("CEFR A2"));
    }

    #[test]
    fn light_level_fixes_clear_errors_and_forbids_unnecessary_word_changes() {
        let preset = Preset::default();
        let prompt = build_system_prompt(&preset, "Text.", &[]);
        assert!(prompt.contains(
            "Fix every clear error: typos, mistyped words (including ones that happen to form another word or acronym), capitalisation, run-on sentences, missing full stops and required commas."
        ));
        assert!(prompt.contains(
            "Do not add, remove or replace words except to fix a clear error."
        ));
        assert!(prompt.contains(
            "Do not rephrase, reorder or change word choice otherwise, and do not \"complete\" intentional stylistic constructions."
        ));
        assert!(prompt.contains("Lists without a final conjunction are intentional."));
        assert!(
            prompt.contains("The Oxford comma rule applies only to lists that already have \"and\" or \"or\".")
        );
        for sample_text in ["The Mill", "The Gadfly", "when I was little", "Spoon"] {
            assert!(!prompt.contains(sample_text), "{prompt}");
        }
    }

    #[test]
    fn grounding_presents_linter_findings_as_hints() {
        let preset = Preset::default();
        let prompt = build_system_prompt(&preset, "This is teh best.", &[sample_diagnostic()]);
        assert!(prompt.contains(
            "Treat them as hints, not orders: judge each from context, ignore false positives, and choose your own fix if the suggestion is wrong."
        ));
        assert!(prompt.contains(
            "A capitalisation hint on an unrecognised word is not a fix: infer the intended word from the sentence rather than just capitalising it."
        ));
    }

    #[test]
    fn grounding_hides_naive_capitalisation_on_a_spelling_overlap() {
        let preset = Preset::default();
        let diagnostics = vec![
            Diagnostic {
                source: DiagnosticSource::Harper,
                start: 0,
                end: 5,
                category: Category::Capitalisation,
                message: "This sentence does not start with a capital letter".to_owned(),
                suggestions: vec![DiagnosticSuggestion {
                    label: "Tiths".to_owned(),
                    replacement: "Tiths".to_owned(),
                }],
                severity: Severity::Suggestion,
                rule: None,
            },
            Diagnostic {
                source: DiagnosticSource::Harper,
                start: 0,
                end: 5,
                category: Category::Spelling,
                message: "Not a recognised word".to_owned(),
                suggestions: Vec::new(),
                severity: Severity::Warning,
                rule: None,
            },
        ];
        let prompt = build_system_prompt(&preset, "tiths is a sentence.", &diagnostics);
        assert!(
            !prompt.contains("→ Tiths"),
            "a blind uppercase must never be shown as the fix:\n{prompt}"
        );
        assert!(
            prompt.contains("- [Capitalisation] “tiths”: This sentence does not start with a capital letter"),
            "{prompt}"
        );
        assert!(
            prompt.contains("- [Spelling] “tiths”: Not a recognised word"),
            "{prompt}"
        );
    }

    #[test]
    fn real_harper_diagnostics_ground_the_first_word_as_a_spelling_error() {
        let preset = Preset::default();
        let text = "tiths is a typo-ridden sentcince with many errors.";
        let diagnostics = crate::lint::harper::lint(text, crate::presets::Language::EnGb);
        let prompt = build_system_prompt(&preset, text, &diagnostics);
        assert!(!prompt.contains("→ Tiths"), "{prompt}");
        assert!(
            prompt.contains("- [Spelling] “tiths”: “tiths” is not a recognised word"),
            "{prompt}"
        );
    }

    #[test]
    fn system_prompt_snapshot_retry_variant() {
        let mut preset = Preset::default();
        preset.reading_level = ReadingLevel::Std;
        preset.context = String::new();
        let prompt = build_retry_system_prompt(&preset, "Hello.", &[]);
        let expected = "\
You are a meticulous proofreader and editor. Language/dialect: English (UK).
Return ONLY the corrected text. No preamble, no explanations, no markdown fences, no quotation marks added around the text.
Strict reminder: your previous reply included extra text or a code fence. Reply with the corrected text and nothing else.
Preserve the author's meaning, voice, paragraph breaks, line breaks, em dashes and quotation style. Do not translate.

Correction level: Fix every clear error: typos, mistyped words (including ones that happen to form another word or acronym), capitalisation, run-on sentences, missing full stops and required commas. Do not add, remove or replace words except to fix a clear error. Do not rephrase, reorder or change word choice otherwise, and do not \"complete\" intentional stylistic constructions. If the text is already correct, return it unchanged. Lists without a final conjunction are intentional. The Oxford comma rule applies only to lists that already have \"and\" or \"or\". Do not simplify the text even when a reading level is set; only correct errors.
Formality: Use a standard, neutral register.
Writing style: Keep a general-purpose style suitable for any audience.
";
        assert_eq!(prompt, expected);
    }

    #[test]
    fn comprehensive_and_creative_fragments() {
        let mut preset = Preset::default();
        preset.correction_level = CorrectionLevel::Comprehensive;
        preset.writing_style = WritingStyle::Creative;
        preset.formality = Formality::Informal;
        preset.language = Language::EnAu;
        let prompt = build_system_prompt(&preset, "Text.", &[]);
        assert!(prompt.contains("English (Australia)"));
        assert!(prompt.contains("Edit thoroughly, including style, tone, flow and concision"));
        assert!(prompt.contains("Use an informal, conversational register."));
        assert!(prompt.contains("Allow creative expression"));
        assert!(!prompt.contains("Do not simplify the text"));
    }

    #[test]
    fn system_prompt_snapshot_comprehensive_informal_creative_en_ca() {
        let mut preset = Preset::default();
        preset.language = Language::EnCa;
        preset.formality = Formality::Informal;
        preset.reading_level = ReadingLevel::C1;
        preset.writing_style = WritingStyle::Creative;
        preset.correction_level = CorrectionLevel::Comprehensive;
        preset.context = String::new();
        preset.ground_with_linters = false;

        let prompt = build_system_prompt(&preset, "Some text.", &[sample_diagnostic()]);
        let expected = "\
You are a meticulous proofreader and editor. Language/dialect: English (Canada).
Return ONLY the corrected text. No preamble, no explanations, no markdown fences, no quotation marks added around the text.
Preserve the author's meaning, voice, paragraph breaks, line breaks, em dashes and quotation style. Do not translate.

Correction level: Edit thoroughly, including style, tone, flow and concision, while keeping the author’s meaning.
Formality: Use an informal, conversational register.
Target reading level: Prefer vocabulary and structures appropriate to CEFR C1.
Writing style: Allow creative expression and vivid phrasing without changing meaning.
";
        assert_eq!(prompt, expected);
    }

    #[test]
    fn system_prompt_snapshot_grounding_off_omits_diagnostics() {
        let mut preset = Preset::default();
        preset.ground_with_linters = false;
        let prompt = build_system_prompt(&preset, "This is teh best.", &[sample_diagnostic()]);
        let expected = "\
You are a meticulous proofreader and editor. Language/dialect: English (UK).
Return ONLY the corrected text. No preamble, no explanations, no markdown fences, no quotation marks added around the text.
Preserve the author's meaning, voice, paragraph breaks, line breaks, em dashes and quotation style. Do not translate.

Correction level: Fix every clear error: typos, mistyped words (including ones that happen to form another word or acronym), capitalisation, run-on sentences, missing full stops and required commas. Do not add, remove or replace words except to fix a clear error. Do not rephrase, reorder or change word choice otherwise, and do not \"complete\" intentional stylistic constructions. If the text is already correct, return it unchanged. Lists without a final conjunction are intentional. The Oxford comma rule applies only to lists that already have \"and\" or \"or\". Do not simplify the text even when a reading level is set; only correct errors.
Formality: Use a standard, neutral register.
Target reading level: Do not simplify vocabulary or sentence structure.
Writing style: Keep a general-purpose style suitable for any audience.

User rules (highest priority, follow exactly): Use Oxford commas
";
        assert_eq!(prompt, expected);
    }

    #[test]
    fn every_language_changes_the_prompt() {
        let base = Preset::default();
        let mut prompts = std::collections::HashSet::new();
        for (language, name) in [
            (Language::EnGb, "English (UK)"),
            (Language::EnUs, "English (US)"),
            (Language::EnCa, "English (Canada)"),
            (Language::EnAu, "English (Australia)"),
        ] {
            let mut preset = base.clone();
            preset.language = language;
            let prompt = build_system_prompt(&preset, "Text.", &[]);
            assert!(
                prompt.starts_with(&format!(
                    "You are a meticulous proofreader and editor. Language/dialect: {name}."
                )),
                "{prompt}"
            );
            prompts.insert(prompt);
        }
        assert_eq!(prompts.len(), 4);
    }

    #[test]
    fn every_formality_changes_the_prompt() {
        let base = Preset::default();
        let mut prompts = std::collections::HashSet::new();
        for (formality, instruction) in [
            (Formality::Standard, "Use a standard, neutral register."),
            (Formality::Formal, "Use a formal, professional register."),
            (
                Formality::Informal,
                "Use an informal, conversational register.",
            ),
        ] {
            let mut preset = base.clone();
            preset.formality = formality;
            let prompt = build_system_prompt(&preset, "Text.", &[]);
            assert!(
                prompt.contains(&format!("Formality: {instruction}")),
                "{prompt}"
            );
            prompts.insert(prompt);
        }
        assert_eq!(prompts.len(), 3);
    }

    #[test]
    fn every_reading_level_changes_the_prompt() {
        let base = Preset::default();
        let mut prompts = std::collections::HashSet::new();
        for level in [
            ReadingLevel::Std,
            ReadingLevel::A1,
            ReadingLevel::A2,
            ReadingLevel::B1,
            ReadingLevel::B2,
            ReadingLevel::C1,
            ReadingLevel::C2,
        ] {
            let mut preset = base.clone();
            preset.reading_level = level;
            let prompt = build_system_prompt(&preset, "Text.", &[]);
            match level {
                ReadingLevel::Std => assert!(!prompt.contains("Target reading level:")),
                ReadingLevel::C2 => assert!(
                    prompt.contains(
                        "Target reading level: Do not simplify vocabulary or sentence structure."
                    ),
                    "{prompt}"
                ),
                other => assert!(
                    prompt.contains(&format!(
                        "Target reading level: Prefer vocabulary and structures appropriate to CEFR {other:?}."
                    )),
                    "{prompt}"
                ),
            }
            prompts.insert(prompt);
        }
        assert_eq!(prompts.len(), 7);
    }

    #[test]
    fn every_writing_style_changes_the_prompt() {
        let base = Preset::default();
        let mut prompts = std::collections::HashSet::new();
        for style in [
            WritingStyle::General,
            WritingStyle::Academic,
            WritingStyle::Business,
            WritingStyle::Casual,
            WritingStyle::Creative,
            WritingStyle::Email,
        ] {
            let mut preset = base.clone();
            preset.writing_style = style;
            let prompt = build_system_prompt(&preset, "Text.", &[]);
            assert!(
                prompt.contains(&format!(
                    "Writing style: {}",
                    writing_style_instruction(style)
                )),
                "{prompt}"
            );
            prompts.insert(prompt);
        }
        assert_eq!(prompts.len(), 6);
    }

    #[test]
    fn every_correction_level_changes_the_prompt() {
        let base = Preset::default();
        let mut prompts = std::collections::HashSet::new();
        for level in [
            CorrectionLevel::Light,
            CorrectionLevel::Standard,
            CorrectionLevel::Comprehensive,
        ] {
            let mut preset = base.clone();
            preset.correction_level = level;
            let prompt = build_system_prompt(&preset, "Text.", &[]);
            assert!(
                prompt.contains(&format!(
                    "Correction level: {}",
                    correction_instruction(level)
                )),
                "{prompt}"
            );
            prompts.insert(prompt);
        }
        assert_eq!(prompts.len(), 3);
    }

    #[test]
    fn context_and_grounding_change_the_prompt() {
        let base = Preset::default();
        let base_prompt = build_system_prompt(&base, "This is teh best.", &[sample_diagnostic()]);

        let mut no_context = base.clone();
        no_context.context = String::new();
        let without_rules =
            build_system_prompt(&no_context, "This is teh best.", &[sample_diagnostic()]);
        assert_ne!(without_rules, base_prompt);
        assert!(!without_rules.contains("User rules"));

        let mut other_context = base.clone();
        other_context.context = "Avoid contractions".to_owned();
        let with_other_rules =
            build_system_prompt(&other_context, "This is teh best.", &[sample_diagnostic()]);
        assert_ne!(with_other_rules, base_prompt);
        assert!(
            with_other_rules
                .contains("User rules (highest priority, follow exactly): Avoid contractions")
        );

        let mut no_grounding = base.clone();
        no_grounding.ground_with_linters = false;
        let ungrounded =
            build_system_prompt(&no_grounding, "This is teh best.", &[sample_diagnostic()]);
        assert_ne!(ungrounded, base_prompt);
        assert!(!ungrounded.contains("A rule-based checker found these issues."));
        assert!(base_prompt.contains("A rule-based checker found these issues."));
    }

    #[test]
    fn linter_toggles_change_the_grounded_prompt() {
        let dir = crate::test_temp_dir("prompt-linter-toggle");
        let text = "This is teh best.";
        let mut preset = Preset::default();
        preset.enable_vale = false;
        preset.context = String::new();

        let harper_on = crate::lint::lint_text(&dir, text, &preset, None);
        assert!(!harper_on.diagnostics.is_empty());
        let grounded_on = build_system_prompt(&preset, text, &harper_on.diagnostics);
        assert!(
            grounded_on.contains("A rule-based checker found these issues."),
            "{grounded_on}"
        );
        assert!(grounded_on.contains("[Spelling] “teh”"), "{grounded_on}");

        let mut harper_off = preset.clone();
        harper_off.enable_harper = false;
        let without_linters = crate::lint::lint_text(&dir, text, &harper_off, None);
        assert!(without_linters.diagnostics.is_empty());
        let grounded_off = build_system_prompt(&harper_off, text, &without_linters.diagnostics);
        assert!(!grounded_off.contains("A rule-based checker found these issues."));
        assert_ne!(grounded_on, grounded_off);
    }

    #[test]
    fn other_writing_styles_have_fragments() {
        for (style, expected) in [
            (WritingStyle::Business, "business"),
            (WritingStyle::Casual, "casual"),
            (WritingStyle::Email, "email"),
        ] {
            assert!(
                writing_style_instruction(style)
                    .to_ascii_lowercase()
                    .contains(expected)
            );
        }
    }

    #[test]
    fn user_message_wraps_text() {
        assert_eq!(
            build_user_message("Hello\nworld."),
            "<text>\nHello\nworld.\n</text>"
        );
    }

    #[test]
    fn temperature_follows_level_unless_overridden() {
        let mut preset = Preset::default();
        preset.correction_level = CorrectionLevel::Light;
        assert_eq!(temperature_for(&preset), 0.1);
        preset.correction_level = CorrectionLevel::Standard;
        assert_eq!(temperature_for(&preset), 0.3);
        preset.correction_level = CorrectionLevel::Comprehensive;
        assert_eq!(temperature_for(&preset), 0.5);
        preset.temperature = Some(0.8);
        assert_eq!(temperature_for(&preset), 0.8);
    }

    #[test]
    fn readability_prompt_snapshot_defines_bands_and_criteria() {
        let prompt = build_readability_system_prompt();
        let expected = "\
You are a readability analyst. Assess the reading level and complexity of the text.
Return ONLY a JSON object with this exact shape:
{\"level\":\"elementary|middle|high|college|graduate\",\"score\":0}
level must be exactly one of: elementary, middle, high, college, graduate.
score must be an integer from 0 to 100. Choose the level that matches the score band:
- elementary: 0-29
- middle: 30-44
- high: 45-59
- college: 60-79
- graduate: 80-100
Judge vocabulary, allusion, syntax and the demands on the reader, not just sentence length.
Use the whole scale so texts within a band are ordered by their demands.
Do not rewrite the text. Do not add markdown fences or commentary.";
        assert_eq!(prompt, expected);
    }

    #[test]
    fn readability_prompt_contains_no_sample_text() {
        let prompt = build_readability_system_prompt();
        for sample_text in [
            "My dog is called Pip",
            "Rain fell all day",
            "Bees are busy insects",
            "riverrun",
            "Lolita",
            "The Gadfly",
            "When I was a child",
        ] {
            assert!(!prompt.contains(sample_text), "{prompt}");
        }
    }

    #[test]
    fn readability_schema_matches_allowed_levels_and_score_range() {
        let schema = readability_response_schema();
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema["required"], json!(["level", "score"]));
        assert_eq!(
            schema["properties"]["level"]["enum"],
            json!(["elementary", "middle", "high", "college", "graduate"])
        );
        assert_eq!(schema["properties"]["score"]["type"], "integer");
        assert_eq!(schema["properties"]["score"]["minimum"], 0);
        assert_eq!(schema["properties"]["score"]["maximum"], 100);
    }

    #[test]
    fn style_prompt_snapshot_default_preset() {
        let preset = Preset::default();
        let prompt = build_style_system_prompt(&preset);
        let expected = "\
You are a writing-style analyst. Language/dialect: English (UK).
Analyse the tone of the text and the voice statistics supplied by the app. Return ONLY a JSON object with this exact shape:
{\"tone\":{\"label\":\"informal|neutral|formal\",\"description\":\"string\"},\"voiceNote\":\"string\"}
tone.label must be exactly one lowercase word: informal, neutral or formal.
tone.description is one concise sentence explaining the overall tone and citing specific features from the text (for example its words, phrasing, punctuation or sentence structure).
voiceNote is one concise sentence about the active/passive voice mix. Treat the supplied percentages as authoritative and do not invent different numbers.
Do not rewrite the text. Do not add markdown fences or commentary.";
        assert_eq!(prompt, expected);
    }

    #[test]
    fn style_user_message_snapshot_includes_text_and_voice_stats() {
        let voice = VoiceStats {
            active_percent: 75.0,
            passive_percent: 25.0,
            active_sentences: 3,
            passive_sentences: 1,
            passive_constructions: 1,
        };
        assert_eq!(
            build_style_user_message("Hello world.", &voice),
            "<text>\nHello world.\n</text>\nLocal voice statistics from the app: Active 75.0%, Passive 25.0%."
        );
    }

    #[test]
    fn explanation_prompt_snapshot_default_preset() {
        let preset = Preset::default();
        let prompt = build_explanation_system_prompt(&preset);
        let expected = "\
You are a meticulous editor summarising proofreading changes. Language/dialect: English (UK).
Return ONLY a JSON object with this exact shape:
{\"summary\":\"string\",\"reasons\":[{\"hunkId\":\"string\",\"reason\":\"string\"}]}
summary is one concise sentence describing the overall changes.
reasons lists one short reason for each hunk id explaining what changed and why. Use the exact hunkId strings supplied by the user and omit hunks that need no reason.
Do not rewrite the text. Do not add markdown fences or commentary.";
        assert_eq!(prompt, expected);
    }

    #[test]
    fn explanation_user_message_snapshot_lists_hunks() {
        let corrections = vec![
            Correction {
                id: "c1".to_owned(),
                orig_start: 0,
                orig_end: 3,
                orig: "I’d".to_owned(),
                replacement: "I wouldn’t".to_owned(),
                category: Category::Grammar,
                severity: CorrectionSeverity::Medium,
                explanation: None,
                suggestions: Vec::new(),
                needs_review: false,
                optional: false,
                warnings: Vec::new(),
            },
            Correction {
                id: "c2".to_owned(),
                orig_start: 10,
                orig_end: 22,
                orig: "personality,".to_owned(),
                replacement: "personality;".to_owned(),
                category: Category::Punctuation,
                severity: CorrectionSeverity::Low,
                explanation: None,
                suggestions: Vec::new(),
                needs_review: false,
                optional: false,
                warnings: Vec::new(),
            },
        ];
        let expected = "\
Hunks to explain:
- hunkId: c1 | category: Grammar | \"I’d\" -> \"I wouldn’t\"
- hunkId: c2 | category: Punctuation | \"personality,\" -> \"personality;\"
";
        assert_eq!(build_explanation_user_message(&corrections), expected);
        assert_eq!(
            build_explanation_user_message(&[]),
            "Hunks to explain:\n(none)\n"
        );
    }

    #[test]
    fn decision_prompt_snapshot_uses_level_questions_and_sentence_context() {
        assert_eq!(
            DECISION_QUESTION,
            "Would the original be marked as an error by a careful editor who respects the author's style? Answer no if the change is only a preference."
        );
        assert_eq!(
            STANDARD_DECISION_QUESTION,
            "Is the proposed version clearly easier to read while keeping the author's meaning and voice?"
        );
        assert_eq!(
            COMPREHENSIVE_DECISION_QUESTION,
            "Does the proposed version change what the author means?"
        );
        let items = vec![DecisionPromptItem {
            id: "hunk-1".to_owned(),
            original_sentence: "This is teh best.".to_owned(),
            changed_sentence: "This is the best.".to_owned(),
        }];
        assert_eq!(
            build_decision_state(&items),
            r#"{"changes":[{"id":"hunk-1","originalSentence":"This is teh best.","changedSentence":"This is the best."}]}"#
        );
        assert_eq!(
            decision_instructions(CorrectionLevel::Light, "hunk-1"),
            "Would the original be marked as an error by a careful editor who respects the author's style? Answer no if the change is only a preference.\n\nJudge change “hunk-1” using its originalSentence and changedSentence in the state."
        );
        assert_eq!(
            decision_instructions(CorrectionLevel::Standard, "hunk-1"),
            "Is the proposed version clearly easier to read while keeping the author's meaning and voice?\n\nJudge change “hunk-1” using its originalSentence and changedSentence in the state."
        );
        assert_eq!(
            decision_instructions(CorrectionLevel::Comprehensive, "hunk-1"),
            "Does the proposed version change what the author means?\n\nJudge change “hunk-1” using its originalSentence and changedSentence in the state."
        );
        assert_eq!(PROBE_STATE, "The sky is blue.");
        assert_eq!(PROBE_QUESTION_ID, "check");
        assert_eq!(PROBE_INSTRUCTIONS, "Is the sky blue?");
        assert_eq!(
            build_probe_questions(),
            json!({
                "check": {
                    "type": "noul",
                    "instructions": "Is the sky blue?"
                }
            })
        );
        assert_eq!(
            build_decision_questions(&items, CorrectionLevel::Light),
            json!({
                "hunk-1": {
                    "type": "noul",
                    "instructions": "Would the original be marked as an error by a careful editor who respects the author's style? Answer no if the change is only a preference.\n\nJudge change “hunk-1” using its originalSentence and changedSentence in the state."
                }
            })
        );
        assert_eq!(
            build_decision_questions(&items, CorrectionLevel::Standard),
            json!({
                "hunk-1": {
                    "type": "noul",
                    "instructions": "Is the proposed version clearly easier to read while keeping the author's meaning and voice?\n\nJudge change “hunk-1” using its originalSentence and changedSentence in the state."
                }
            })
        );
        assert_eq!(
            build_decision_questions(&items, CorrectionLevel::Comprehensive),
            json!({
                "hunk-1": {
                    "type": "noul",
                    "instructions": "Does the proposed version change what the author means?\n\nJudge change “hunk-1” using its originalSentence and changedSentence in the state."
                }
            })
        );
    }

    #[test]
    fn decision_prompt_contains_no_sample_text() {
        assert_eq!(
            build_decision_questions(&[], CorrectionLevel::Light),
            json!({})
        );
        for sample_text in ["The Gadfly", "When I was little", "My dog is called Pip"] {
            assert!(!DECISION_QUESTION.contains(sample_text));
            assert!(!STANDARD_DECISION_QUESTION.contains(sample_text));
            assert!(!COMPREHENSIVE_DECISION_QUESTION.contains(sample_text));
        }
    }

    #[test]
    fn repetition_prompt_snapshot_defines_verdicts_and_criteria() {
        let prompt = build_repetition_system_prompt();
        let expected = "\
You are a repetition analyst reviewing repeated words and phrases flagged by a rule-based checker.
You receive JSON listing each repeated item with its id, kind, term, count, severity and the sentences where it appears.
Decide for each item whether the repetition is intentional or distracting.
Intentional means the repetition serves rhetoric, rhythm, emphasis or structure, or is a necessary term with no natural substitute.
Distracting means the repetition is accidental, weakens clarity or could easily be varied.
Return ONLY a JSON object with this exact shape:
{\"items\":[{\"id\":\"string\",\"verdict\":\"intentional|distracting\",\"reason\":\"string\"}]}
verdict must be exactly intentional or distracting.
reason is one concise sentence explaining the verdict.
Include exactly one entry for every id supplied by the user, using the exact id strings.
Do not rewrite the text. Do not add markdown fences or commentary.";
        assert_eq!(prompt, expected);
    }

    #[test]
    fn repetition_prompt_contains_no_sample_text() {
        let prompt = build_repetition_system_prompt();
        for sample_text in [
            "My dog is called Pip",
            "Rain fell all day",
            "Bees are busy insects",
            "riverrun",
            "Lolita",
            "The Gadfly",
            "When I was a child",
            "when I was little",
            "The Spoon Murders",
        ] {
            assert!(!prompt.contains(sample_text), "{prompt}");
        }
    }

    #[test]
    fn repetition_user_message_is_json_with_items_and_sentences() {
        let items = vec![
            RepetitionReviewItem {
                id: "word:echo".to_owned(),
                kind: "word".to_owned(),
                term: "echo".to_owned(),
                count: 8,
                severity: crate::analysis::repetition::RepetitionSeverity::High,
                sentences: vec!["Echo one.".to_owned(), "Echo two.".to_owned()],
            },
            RepetitionReviewItem {
                id: "phrase:quiet river".to_owned(),
                kind: "phrase".to_owned(),
                term: "quiet river".to_owned(),
                count: 6,
                severity: crate::analysis::repetition::RepetitionSeverity::Medium,
                sentences: vec!["The quiet river runs.".to_owned()],
            },
        ];
        let message = build_repetition_user_message(&items);
        let expected = concat!(
            "{\"items\":[",
            "{\"id\":\"word:echo\",\"kind\":\"word\",\"term\":\"echo\",\"count\":8,\"severity\":\"high\",\"sentences\":[\"Echo one.\",\"Echo two.\"]},",
            "{\"id\":\"phrase:quiet river\",\"kind\":\"phrase\",\"term\":\"quiet river\",\"count\":6,\"severity\":\"medium\",\"sentences\":[\"The quiet river runs.\"]}",
            "]}"
        );
        assert_eq!(message, expected);
        assert_eq!(
            build_repetition_user_message(&[]),
            "{\"items\":[]}"
        );
    }

    #[test]
    fn repetition_schema_is_closed_and_requires_every_item_field() {
        let schema = repetition_response_schema();
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema["required"], json!(["items"]));
        let item = &schema["properties"]["items"]["items"];
        assert_eq!(item["type"], "object");
        assert_eq!(item["additionalProperties"], false);
        assert_eq!(item["required"], json!(["id", "verdict", "reason"]));
        assert_eq!(
            item["properties"]["verdict"]["enum"],
            json!(["intentional", "distracting"])
        );
        assert_eq!(item["properties"]["id"]["type"], "string");
        assert_eq!(item["properties"]["reason"]["type"], "string");
    }

    #[test]
    fn analysis_response_schemas_are_closed_and_required() {
        let style = style_response_schema();
        assert_eq!(style["type"], "object");
        assert_eq!(style["additionalProperties"], false);
        assert_eq!(style["required"], json!(["tone", "voiceNote"]));
        assert_eq!(
            style["properties"]["tone"]["required"],
            json!(["label", "description"])
        );
        assert_eq!(style["properties"]["tone"]["additionalProperties"], false);
        assert_eq!(
            style["properties"]["tone"]["properties"]["label"]["enum"],
            json!(["informal", "neutral", "formal"])
        );
        assert!(
            style["properties"]["tone"]["properties"]["description"]["description"]
                .as_str()
                .unwrap()
                .contains("features from the text")
        );
        assert_eq!(style["properties"]["voiceNote"]["type"], "string");

        let explanation = explanation_response_schema();
        assert_eq!(explanation["type"], "object");
        assert_eq!(explanation["additionalProperties"], false);
        assert_eq!(explanation["required"], json!(["summary", "reasons"]));
        let item = &explanation["properties"]["reasons"]["items"];
        assert_eq!(item["required"], json!(["hunkId", "reason"]));
        assert_eq!(item["additionalProperties"], false);
    }
}
