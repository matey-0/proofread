//! Prompt construction. All model instructions live in this file.
//!
//! Each preset field maps to one sentence. `tests` below hold full prompt
//! snapshots; changing any prompt text requires updating those snapshots.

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
            "Fix only clear errors in grammar, spelling and punctuation. Do not rephrase, reorder or change word choice otherwise. If the text is already correct, return it unchanged. Do not simplify the text even when a reading level is set; only correct errors."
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

fn format_diagnostic(diagnostic: &Diagnostic, text: &str) -> String {
    let span = utf16_slice(text, diagnostic.start, diagnostic.end);
    let label = category_label(diagnostic.category);
    let replacements: Vec<&str> = diagnostic
        .suggestions
        .iter()
        .map(|suggestion| suggestion.replacement.as_str())
        .collect();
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
        prompt.push_str("\nA rule-based checker found these issues. Fix each one unless doing so would violate the user rules:\n");
        for diagnostic in diagnostics {
            prompt.push_str(&format_diagnostic(diagnostic, text));
            prompt.push('\n');
        }
    }

    prompt
}

/// Build the user message: the raw text wrapped in a `<text>` element.
pub fn build_user_message(text: &str) -> String {
    format!("<text>\n{text}\n</text>")
}

#[cfg(test)]
mod tests {
    use super::*;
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

Correction level: Fix only clear errors in grammar, spelling and punctuation. Do not rephrase, reorder or change word choice otherwise. If the text is already correct, return it unchanged. Do not simplify the text even when a reading level is set; only correct errors.
Formality: Use a standard, neutral register.
Target reading level: Do not simplify vocabulary or sentence structure.
Writing style: Keep a general-purpose style suitable for any audience.

User rules (highest priority, follow exactly): Use Oxford commas

A rule-based checker found these issues. Fix each one unless doing so would violate the user rules:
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

Correction level: Fix only clear errors in grammar, spelling and punctuation. Do not rephrase, reorder or change word choice otherwise. If the text is already correct, return it unchanged. Do not simplify the text even when a reading level is set; only correct errors.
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

Correction level: Fix only clear errors in grammar, spelling and punctuation. Do not rephrase, reorder or change word choice otherwise. If the text is already correct, return it unchanged. Do not simplify the text even when a reading level is set; only correct errors.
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
}
